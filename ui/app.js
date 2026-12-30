(() => {
  const invoke = window.__TAURI__?.core?.invoke;
  const CONTROL_MODES = ["Default", "Eco Mode", "AMD Spec", "PBO", "PBO Advanced", "Manual"];
  const CO_MODES = ["OFF", "All Cores", "Per Die", "Per Core"];
  const EXPO_MODES = ["OFF", "Persistent", "OTF"];
  const EXPO_PROFILES = ["EXPO 1", "EXPO 2", "OPP"];

  const GAUGE_DEFS = [
    { key: "peakClock", label: "Peak Clock Speed", ram: false },
    { key: "cpuTemp", label: "CPU Temperature", ram: false },
    { key: "cpuPower", label: "CPU Power", ram: false },
    { key: "socPower", label: "SOC Telemetry Power", ram: false },
    { key: "ppt", label: "PPT", ram: false },
    { key: "tdc", label: "TDC (CPU)", ram: false },
    { key: "edc", label: "EDC (CPU)", ram: false },
    { key: "vcore", label: "CPU Telemetry Voltage", ram: false },
    { key: "socVolt", label: "SOC Telemetry Voltage", ram: true },
    { key: "fclk", label: "I/O Clock Speed (FCLK)", ram: true },
    { key: "uclk", label: "Memory Ctrl (UCLK)", ram: true },
    { key: "mclk", label: "Memory Clock", ram: true },
  ];

  const CIRC = 2 * Math.PI * 23 * 0.75; // 270 deg arc on r=23
  const state = {
    page: "dashboard",
    dashSec: "cpu",
    tuneMode: "workspace",
    tuneSec: "cpu",
    setSec: "preferences",
    memUnit: "MT/s",
    intervalSec: 1,
    pollTimer: null,
    info: null,
    tuningHydrated: false,
    connectedDaemon: false,
    socketPath: "/run/ryzencontrold.sock",
    profiles: [],
    activeProfileIdx: 0,
    gaugeVisible: Object.fromEntries(GAUGE_DEFS.map((g) => [g.key, true])),
    showCcd0: true,
    showCcd1: true,
    expoMode: "OTF",
    expoProfile: "EXPO 1",
    tuning: {
      controlMode: "Default",
      autoOverclock: false,
      coMode: "OFF",
      coAllCores: -15,
      coPerCore: new Array(16).fill(0),
      pptLimitW: 200,
      tdcLimitA: 160,
      edcLimitA: 225,
      thermalLimitC: 90,
      boostOverrideMhz: 0,
      pboScalar: 1,
      coreSync: false,
      targetFreqMhz: 4300,
    },
    stressRunning: false,
  };

  // Persistent DOM caches so bars & gauges glide smoothly instead of recreating from 0
  const gaugeEls = {};
  const dashCoreEls = {};
  const tuneCoreEls = {};
  let dashCcdTemps = {};
  let coresBuiltFor = -1;

  const $ = (sel) => document.querySelector(sel);
  const $$ = (sel) => Array.from(document.querySelectorAll(sel));

  function toast(msg, isErr = false) {
    const el = $("#toast-msg");
    if (!el) return;
    el.textContent = msg || "";
    el.classList.toggle("err", !!isErr);
  }

  function buildGauges() {
    const grid = $("#gauges-grid");
    const menu = $("#gauge-menu");
    grid.innerHTML = "";
    menu.innerHTML = "";

    for (const def of GAUGE_DEFS) {
      const card = document.createElement("div");
      card.className = "gauge-card";
      card.innerHTML = `
        <svg class="gauge-svg" viewBox="0 0 58 58">
          <g transform="rotate(135 29 29)">
            <circle class="gauge-track" cx="29" cy="29" r="23" stroke-dasharray="${CIRC} ${2 * Math.PI * 23}" />
            <circle class="gauge-arc" cx="29" cy="29" r="23" stroke-dasharray="${CIRC} ${2 * Math.PI * 23}" stroke-dashoffset="${CIRC}" />
          </g>
          <text class="gauge-pct" x="29" y="29">0%</text>
        </svg>
        <div class="gauge-meta">
          <div class="gauge-lbl">${def.label}</div>
          <div class="gauge-val-row"><span class="gauge-val">--</span><span class="gauge-unit"></span></div>
          <div class="gauge-sub"></div>
        </div>`;
      grid.appendChild(card);
      gaugeEls[def.key] = {
        def,
        card,
        arc: card.querySelector(".gauge-arc"),
        pct: card.querySelector(".gauge-pct"),
        val: card.querySelector(".gauge-val"),
        unit: card.querySelector(".gauge-unit"),
        sub: card.querySelector(".gauge-sub"),
      };

      const lbl = document.createElement("label");
      lbl.innerHTML = `<input type="checkbox" checked /><span>${def.label}</span>`;
      const cb = lbl.querySelector("input");
      cb.addEventListener("change", () => {
        state.gaugeVisible[def.key] = cb.checked;
        applyGaugeVisibility();
      });
      menu.appendChild(lbl);
    }

    const actions = document.createElement("div");
    actions.className = "popover-actions";
    actions.innerHTML = `<button class="btn btn-sm" id="g-all">All</button><button class="btn btn-sm" id="g-none">None</button>`;
    menu.appendChild(actions);
    menu.querySelector("#g-all").onclick = () => {
      for (const g of GAUGE_DEFS) state.gaugeVisible[g.key] = true;
      menu.querySelectorAll("input[type=checkbox]").forEach((c) => (c.checked = true));
      applyGaugeVisibility();
    };
    menu.querySelector("#g-none").onclick = () => {
      for (const g of GAUGE_DEFS) state.gaugeVisible[g.key] = false;
      menu.querySelectorAll("input[type=checkbox]").forEach((c) => (c.checked = false));
      applyGaugeVisibility();
    };
  }

  function applyGaugeVisibility() {
    const isRam = state.dashSec === "ram";
    for (const def of GAUGE_DEFS) {
      const show = state.gaugeVisible[def.key] && (!isRam || def.ram);
      gaugeEls[def.key].card.classList.toggle("hidden", !show);
    }
  }

  function setGauge(key, progress, valText, unitText, subText = "", ringColor = "") {
    const g = gaugeEls[key];
    if (!g) return;
    const p = Math.max(0, Math.min(1, Number.isFinite(progress) ? progress : 0));
    g.arc.style.strokeDashoffset = String(CIRC * (1 - p));
    if (ringColor) g.arc.style.stroke = ringColor;
    else g.arc.style.stroke = "";
    g.pct.textContent = `${Math.round(p * 100)}%`;
    g.val.textContent = valText;
    g.unit.textContent = unitText;
    g.sub.textContent = subText;
  }

  function buildCoreLists(cores) {
    const dashGrid = $("#dash-cores-grid");
    const tuneGrid = $("#tune-cores-grid");
    dashGrid.innerHTML = "";
    tuneGrid.innerHTML = "";
    dashCcdTemps = {};
    for (const k of Object.keys(dashCoreEls)) delete dashCoreEls[k];
    for (const k of Object.keys(tuneCoreEls)) delete tuneCoreEls[k];

    const ccds = [...new Set(cores.map((c) => c.ccdIndex))].sort((a, b) => a - b);
    for (const ccd of ccds) {
      const dBox = document.createElement("div");
      dBox.className = "ccd-box";
      dBox.innerHTML = `<div class="ccd-head"><span class="ccd-name">CCD ${ccd} · CCX 0</span><span class="ccd-temp">-- °C</span></div>`;
      dashCcdTemps[ccd] = dBox.querySelector(".ccd-temp");
      dashGrid.appendChild(dBox);

      const tBox = document.createElement("div");
      tBox.className = "ccd-box";
      tBox.id = `tune-ccd-${ccd}`;
      tBox.innerHTML = `<div class="ccd-head"><span class="ccd-name">CCD ${ccd} · CCX 0</span></div>`;
      tuneGrid.appendChild(tBox);

      for (const c of cores.filter((x) => x.ccdIndex === ccd)) {
        const markerChar = c.ccdBestMarker === 1 ? "★" : c.ccdBestMarker === 2 ? "●" : "";
        const markerCls = c.ccdBestMarker === 1 ? "star" : c.ccdBestMarker === 2 ? "dot" : "";

        const dRow = document.createElement("div");
        dRow.className = "core-row";
        dRow.innerHTML = `
          <span class="core-marker ${markerCls}">${markerChar}</span>
          <span class="core-name">Core ${c.coreId}</span>
          <div class="core-bar-track"><div class="core-bar-fill"></div></div>
          <span class="core-mhz">0 MHz</span>
          <span class="core-temp">--</span>
          <span class="core-pwr">--</span>`;
        dBox.appendChild(dRow);
        dashCoreEls[c.coreId] = {
          bar: dRow.querySelector(".core-bar-fill"),
          mhz: dRow.querySelector(".core-mhz"),
          temp: dRow.querySelector(".core-temp"),
          pwr: dRow.querySelector(".core-pwr"),
        };

        const tRow = document.createElement("div");
        tRow.className = "core-row";
        tRow.innerHTML = `
          <span class="core-marker ${markerCls}">${markerChar}</span>
          <span class="core-name">Core ${c.coreId}</span>
          <div class="core-bar-track"><div class="core-bar-fill"></div></div>
          <span class="core-mhz">0 MHz</span>
          <div class="core-co-wrap hidden">
            <input type="range" class="range" min="-50" max="30" step="1" value="${state.tuning.coPerCore[c.coreId] || 0}" style="width:86px" />
            <span class="core-co-val">0</span>
          </div>`;
        const rng = tRow.querySelector("input[type=range]");
        const coVal = tRow.querySelector(".core-co-val");
        rng.addEventListener("input", () => {
          const v = Number(rng.value);
          state.tuning.coPerCore[c.coreId] = v;
          coVal.textContent = v > 0 ? `+${v}` : String(v);
        });
        tBox.appendChild(tRow);
        tuneCoreEls[c.coreId] = {
          bar: tRow.querySelector(".core-bar-fill"),
          mhz: tRow.querySelector(".core-mhz"),
          coWrap: tRow.querySelector(".core-co-wrap"),
          coRange: rng,
          coVal,
          barTrack: tRow.querySelector(".core-bar-track"),
        };
      }
    }
    coresBuiltFor = cores.length;
    applyCcdVisibility();
    syncTuningInputs();
  }

  function updateCoreRow(el, c) {
    if (!el) return;
    const limitMhz = Math.max(5000, (c.limitGhz || 5.75) * 1000);
    const pct = Math.max(0, Math.min(100, (c.effClockMhz / limitMhz) * 100));
    el.bar.style.width = `${pct.toFixed(1)}%`;
    el.bar.classList.toggle("high", c.effClockMhz > 3500);
    el.bar.classList.toggle("mid", c.effClockMhz > 1500 && c.effClockMhz <= 3500);
    el.mhz.textContent = `${Math.round(c.effClockMhz)} MHz`;
    if (el.temp) el.temp.textContent = c.tempC > 0 ? `${c.tempC.toFixed(1)}°C` : "--";
    if (el.pwr) el.pwr.textContent = c.powerW > 0 ? `${c.powerW.toFixed(1)}W` : "--";
  }

  function renderPills(containerId, items, activeItem, onClick, gold = false) {
    const c = $(containerId);
    c.innerHTML = "";
    for (const item of items) {
      const b = document.createElement("button");
      b.className = `pill${gold ? " gold" : ""}${item === activeItem ? " active" : ""}`;
      b.textContent = item;
      b.onclick = () => onClick(item);
      c.appendChild(b);
    }
  }

  function syncTuningInputs() {
    const t = state.tuning;
    renderPills("#sys-control-pills", CONTROL_MODES, t.controlMode, (m) => {
      t.controlMode = m;
      syncTuningInputs();
    });
    renderPills("#cpu-control-pills", CONTROL_MODES, t.controlMode, (m) => {
      t.controlMode = m;
      syncTuningInputs();
    });
    renderPills("#co-mode-pills", CO_MODES, t.coMode, (m) => {
      t.coMode = m;
      syncTuningInputs();
    });
    renderPills("#expo-mode-pills", EXPO_MODES, state.expoMode, (m) => {
      state.expoMode = m;
      syncTuningInputs();
    }, true);
    renderPills("#expo-prof-pills", EXPO_PROFILES, state.expoProfile, (m) => {
      state.expoProfile = m;
      syncTuningInputs();
    }, true);

    $$(".mode-tile").forEach((b) => {
      b.classList.toggle("active", (b.dataset.auto === "true") === !!t.autoOverclock);
    });

    $("#pbo-card").classList.toggle(
      "hidden",
      !["PBO", "PBO Advanced", "Eco Mode"].includes(t.controlMode)
    );
    $("#co-all-row").classList.toggle("hidden", t.coMode !== "All Cores");

    $("#in-ppt").value = t.pptLimitW;
    $("#in-tdc").value = t.tdcLimitA;
    $("#in-edc").value = t.edcLimitA;
    $("#in-thm").value = t.thermalLimitC;
    $("#in-boost").value = t.boostOverrideMhz;
    $("#in-scalar").value = t.pboScalar;
    $("#in-co-all").value = t.coAllCores;
    $("#val-co-all").textContent = t.coAllCores > 0 ? `+${t.coAllCores}` : String(t.coAllCores);
    $("#in-core-sync").checked = !!t.coreSync;
    $("#in-target-freq").value = t.targetFreqMhz;

    const perCore = t.coMode === "Per Core";
    for (const id of Object.keys(tuneCoreEls)) {
      const el = tuneCoreEls[id];
      el.coWrap.classList.toggle("hidden", !perCore);
      el.barTrack.classList.toggle("hidden", perCore);
      el.mhz.classList.toggle("hidden", perCore);
      const v = t.coPerCore[id] || 0;
      el.coRange.value = v;
      el.coVal.textContent = v > 0 ? `+${v}` : String(v);
    }
  }

  function applyCcdVisibility() {
    const c0 = $("#tune-ccd-0");
    const c1 = $("#tune-ccd-1");
    if (c0) c0.classList.toggle("hidden", !state.showCcd0);
    if (c1) c1.classList.toggle("hidden", !state.showCcd1);
    $("#toggle-ccd0").classList.toggle("active", state.showCcd0);
    $("#toggle-ccd1").classList.toggle("active", state.showCcd1);
  }

  function updateInfoView() {
    const info = state.info;
    if (!info) return;
    $("#dash-subheading").textContent =
      state.dashSec === "ram" ? `${info.memoryTotalGb} GB ${info.memoryType}` : info.cpuModel;
    $("#tune-subheading").textContent =
      state.tuneSec === "ram" ? `${info.memoryTotalGb} GB ${info.memoryType}` : info.cpuModel;
    $("#toggle-ccd1").classList.toggle("hidden", info.ccdCount < 2);

    const rows = [
      ["Daemon Mode", state.connectedDaemon ? "Connected to ryzencontrold" : "Direct in-process read-only fallback"],
      ["Socket Path", state.socketPath],
      ["CPU Model", info.cpuModel],
      ["Codename", `${info.codenameName} (Fam ${info.cpuFamily}, Model ${info.cpuModelNum})`],
      ["Topology", `${info.coreCount}C / ${info.threadCount}T / ${info.ccdCount} CCD`],
      ["ryzen_smu Driver", info.ryzenSmuPresent ? `v${info.ryzenSmuVersion}` : "Not loaded"],
      ["SMU Firmware", info.smuFwVersion || "--"],
      ["PM Table", `${info.pmTableVersion || "--"} (${info.pmTableSize || 0} bytes)`],
      ["Scaling Driver", info.scalingDriver || "--"],
      ["Privileges", info.isRoot ? (info.smuWritesEnabled ? "Root (SMU writes ON)" : "Root (safe mode)") : "Unprivileged (read-only)"],
    ];
    $("#info-grid").innerHTML = rows
      .map(([k, v]) => `<div class="info-k">${k}</div><div class="info-v">${v}</div>`)
      .join("");
  }

  function renderTelemetry(env) {
    state.connectedDaemon = env.connectedDaemon;
    const t = env.telemetry;
    $("#status-dot").classList.add("ok");
    $("#status-text").textContent = state.connectedDaemon
      ? `Daemon · SMU ${state.info?.smuFwVersion || "OK"}`
      : `Direct · SMU ${state.info?.smuFwVersion || "OK"}`;

    setGauge("peakClock", t.peakClockMhz / 5750, Math.round(t.peakClockMhz), "MHz");
    setGauge(
      "cpuTemp",
      t.thmValueC / Math.max(1, t.thmLimitC),
      t.thmValueC.toFixed(1),
      "°C",
      `Limit ${Math.round(t.thmLimitC)} °C`,
      t.thmValueC > 85 ? "#e05252" : ""
    );
    setGauge("cpuPower", t.pptValueW / Math.max(1, t.pptLimitW), t.pptValueW.toFixed(2), "W");
    setGauge("socPower", t.socPowerW / 40, t.socPowerW.toFixed(2), "W");
    setGauge("ppt", t.pptValueW / Math.max(1, t.pptLimitW), Math.round((t.pptValueW / Math.max(1, t.pptLimitW)) * 100), `% of ${Math.round(t.pptLimitW)} W`);
    setGauge("tdc", t.tdcValueA / Math.max(1, t.tdcLimitA), Math.round((t.tdcValueA / Math.max(1, t.tdcLimitA)) * 100), `% of ${Math.round(t.tdcLimitA)} A`);
    setGauge("edc", t.edcValueA / Math.max(1, t.edcLimitA), Math.round((t.edcValueA / Math.max(1, t.edcLimitA)) * 100), `% of ${Math.round(t.edcLimitA)} A`);
    setGauge("vcore", t.vcorePeakV / 1.55, t.vcorePeakV.toFixed(3), "V", `Avg ${t.vcoreAvgV.toFixed(3)} V`);
    setGauge("socVolt", t.socTelemetryVoltageV / 1.4, t.socTelemetryVoltageV.toFixed(3), "V");
    setGauge("fclk", t.fclkMhz / 2400, Math.round(t.fclkMhz), "MHz");
    setGauge("uclk", t.uclkMhz / 3600, Math.round(t.uclkMhz), "MHz");
    setGauge(
      "mclk",
      t.mclkMhz / 3600,
      state.memUnit === "MT/s" ? Math.round(t.memClockMts) : Math.round(t.mclkMhz),
      state.memUnit
    );

    $("#sum-mode").textContent = t.tuningState.controlMode;
    $("#sum-co").textContent =
      t.tuningState.coMode === "All Cores"
        ? `All Cores (${t.tuningState.coAllCores > 0 ? "+" : ""}${t.tuningState.coAllCores})`
        : t.tuningState.coMode;
    if (!state.tuningHydrated && t.tuningState) {
      state.tuningHydrated = true;
      Object.assign(state.tuning, t.tuningState);
      syncTuningInputs();
    }
    $("#sum-ccd-temp").textContent = `${t.ccd0TempC.toFixed(1)}°C / ${t.ccd1TempC.toFixed(1)}°C`;
    $("#sum-vddio").textContent = `${t.vddioVoltageV.toFixed(3)} V`;

    $("#ram-mclk").textContent = `${state.memUnit === "MT/s" ? Math.round(t.memClockMts) : Math.round(t.mclkMhz)} ${state.memUnit}`;
    $("#ram-fclk").textContent = `${Math.round(t.fclkMhz)} MHz`;
    $("#ram-uclk").textContent = `${Math.round(t.uclkMhz)} MHz`;
    $("#ram-vddio").textContent = `${t.vddioVoltageV.toFixed(3)} V`;

    if (dashCcdTemps[0]) dashCcdTemps[0].textContent = `${t.ccd0TempC.toFixed(1)} °C`;
    if (dashCcdTemps[1]) dashCcdTemps[1].textContent = `${t.ccd1TempC.toFixed(1)} °C`;

    if (coresBuiltFor !== t.cores.length) {
      buildCoreLists(t.cores);
    }
    for (const c of t.cores) {
      updateCoreRow(dashCoreEls[c.coreId], c);
      updateCoreRow(tuneCoreEls[c.coreId], c);
    }
  }

  async function refresh() {
    if (!invoke) return;
    try {
      const env = await invoke("get_telemetry");
      renderTelemetry(env);
    } catch (e) {
      $("#status-dot").classList.remove("ok");
      $("#status-text").textContent = `Error: ${e}`;
    }
  }

  function startPolling() {
    if (state.pollTimer) clearInterval(state.pollTimer);
    state.pollTimer = setInterval(refresh, state.intervalSec * 1000);
  }

  function renderProfileSelect() {
    const sel = $("#profile-select");
    sel.innerHTML = state.profiles
      .map((p, i) => `<option value="${i}">${p.name}</option>`)
      .join("");
    sel.value = String(state.activeProfileIdx);
    $("#btn-del-profile").disabled = state.profiles.length <= 1;
  }

  function bindEvents() {
    // Top nav
    $$(".nav-tab").forEach((b) => {
      b.onclick = () => {
        state.page = b.dataset.page;
        $$(".nav-tab").forEach((x) => x.classList.toggle("active", x === b));
        $$(".page").forEach((p) => p.classList.toggle("active", p.id === `page-${state.page}`));
      };
    });

    // Dashboard sidebar
    $$("[data-dash-sec]").forEach((b) => {
      b.onclick = () => {
        state.dashSec = b.dataset.dashSec;
        $$("[data-dash-sec]").forEach((x) => x.classList.toggle("active", x === b));
        $("#dash-heading").textContent = state.dashSec.toUpperCase() === "SYSTEM" ? "System" : state.dashSec.toUpperCase();
        $("#dash-tuning-summary").classList.toggle("hidden", state.dashSec === "ram");
        $("#dash-cores-section").classList.toggle("hidden", state.dashSec === "ram");
        applyGaugeVisibility();
        updateInfoView();
      };
    });

    // Tuning subtabs
    $$("[data-tune-mode]").forEach((b) => {
      b.onclick = () => {
        state.tuneMode = b.dataset.tuneMode;
        $$("[data-tune-mode]").forEach((x) => x.classList.toggle("active", x === b));
        $("#profile-controls").classList.toggle("hidden", state.tuneMode !== "profile");
        $("#tune-eyebrow").textContent = state.tuneMode === "profile" ? (state.profiles[state.activeProfileIdx]?.name || "Profile") : "Current State";
      };
    });

    // Tuning sidebar
    $$("[data-tune-sec]").forEach((b) => {
      b.onclick = () => {
        state.tuneSec = b.dataset.tuneSec;
        $$("[data-tune-sec]").forEach((x) => x.classList.toggle("active", x === b));
        $("#tune-heading").textContent = state.tuneSec === "system" ? "System" : state.tuneSec.toUpperCase();
        $$(".tune-view").forEach((v) => v.classList.toggle("hidden", v.id !== `tune-view-${state.tuneSec}`));
        updateInfoView();
      };
    });

    // Settings sidebar
    $$("[data-set-sec]").forEach((b) => {
      b.onclick = () => {
        state.setSec = b.dataset.setSec;
        $$("[data-set-sec]").forEach((x) => x.classList.toggle("active", x === b));
        $$(".set-view").forEach((v) => v.classList.toggle("hidden", v.id !== `set-view-${state.setSec}`));
      };
    });

    // Gauge customize popover
    $("#btn-gauge-menu").onclick = (e) => {
      e.stopPropagation();
      $("#gauge-menu").classList.toggle("hidden");
    };
    document.addEventListener("click", (e) => {
      if (!e.target.closest(".popover-wrap")) $("#gauge-menu").classList.add("hidden");
    });

    // Tuning inputs
    $$(".mode-tile").forEach((b) => {
      b.onclick = () => {
        state.tuning.autoOverclock = b.dataset.auto === "true";
        state.tuning.controlMode = state.tuning.autoOverclock ? "PBO Advanced" : "Default";
        syncTuningInputs();
      };
    });
    $("#in-ppt").onchange = (e) => (state.tuning.pptLimitW = Number(e.target.value));
    $("#in-tdc").onchange = (e) => (state.tuning.tdcLimitA = Number(e.target.value));
    $("#in-edc").onchange = (e) => (state.tuning.edcLimitA = Number(e.target.value));
    $("#in-thm").onchange = (e) => (state.tuning.thermalLimitC = Number(e.target.value));
    $("#in-boost").onchange = (e) => (state.tuning.boostOverrideMhz = Number(e.target.value));
    $("#in-scalar").onchange = (e) => (state.tuning.pboScalar = Number(e.target.value));
    $("#in-co-all").oninput = (e) => {
      const v = Number(e.target.value);
      state.tuning.coAllCores = v;
      $("#val-co-all").textContent = v > 0 ? `+${v}` : String(v);
    };
    $("#in-core-sync").onchange = (e) => (state.tuning.coreSync = e.target.checked);
    $("#in-target-freq").onchange = (e) => (state.tuning.targetFreqMhz = Number(e.target.value));
    $("#toggle-ccd0").onclick = () => { state.showCcd0 = !state.showCcd0; applyCcdVisibility(); };
    $("#toggle-ccd1").onclick = () => { state.showCcd1 = !state.showCcd1; applyCcdVisibility(); };

    // Actions
    $("#btn-refresh").onclick = refresh;
    $("#btn-apply").onclick = async () => {
      const res = await invoke("apply_tuning", { params: state.tuning });
      toast(res.error || res.warnings || res.applied || "Applied", !res.ok || !!res.warnings);
      state.tuningHydrated = false;
      await refresh();
    };
    $("#btn-discard").onclick = async () => {
      const res = await invoke("reset_defaults");
      toast(res.error || res.warnings || res.applied || "Reset", !res.ok || !!res.warnings);
      state.tuningHydrated = false;
      await refresh();
    };

    // Profiles
    $("#profile-select").onchange = (e) => {
      state.activeProfileIdx = Number(e.target.value);
      const p = state.profiles[state.activeProfileIdx];
      if (p) {
        Object.assign(state.tuning, p);
        $("#tune-eyebrow").textContent = p.name;
        syncTuningInputs();
      }
    };
    $("#btn-save-profile").onclick = () => $("#modal-save").classList.remove("hidden");
    $("#btn-modal-cancel").onclick = () => $("#modal-save").classList.add("hidden");
    $("#btn-modal-ok").onclick = async () => {
      const name = $("#in-profile-name").value.trim() || `Profile ${state.profiles.length + 1}`;
      state.profiles = await invoke("save_profile", { profile: { name, ...state.tuning } });
      state.activeProfileIdx = state.profiles.findIndex((p) => p.name === name);
      renderProfileSelect();
      $("#modal-save").classList.add("hidden");
      $("#in-profile-name").value = "";
      toast(`Saved profile '${name}'`);
    };
    $("#btn-dup-profile").onclick = async () => {
      state.profiles = await invoke("duplicate_profile", { index: state.activeProfileIdx });
      renderProfileSelect();
    };
    $("#btn-del-profile").onclick = async () => {
      state.profiles = await invoke("delete_profile", { index: state.activeProfileIdx });
      state.activeProfileIdx = Math.max(0, state.activeProfileIdx - 1);
      renderProfileSelect();
    };

    // Settings
    $("#in-interval").onchange = (e) => {
      state.intervalSec = Math.max(1, Math.min(10, Number(e.target.value) || 1));
      startPolling();
    };
    $("#in-mem-unit").onchange = (e) => {
      state.memUnit = e.target.value;
      refresh();
    };
    $("#btn-stress").onclick = async () => {
      if (state.stressRunning) {
        await invoke("stop_stress_test");
        state.stressRunning = false;
        $("#btn-stress").textContent = "Run Stress Test";
      } else {
        const dur = Math.max(5, Math.min(300, Number($("#in-stress-dur").value) || 30));
        await invoke("start_stress_test", { durationSec: dur });
        state.stressRunning = true;
        $("#btn-stress").textContent = "Stop Test";
      }
    };
  }

  async function init() {
    buildGauges();
    bindEvents();
    syncTuningInputs();
    if (!invoke) {
      $("#status-text").textContent = "Tauri API missing";
      return;
    }
    const env = await invoke("get_system_info");
    state.info = env.info;
    state.connectedDaemon = env.connectedDaemon;
    state.socketPath = env.socketPath;
    state.profiles = await invoke("get_profiles");
    renderProfileSelect();
    updateInfoView();
    await refresh();
    startPolling();
  }

  init();
})();
