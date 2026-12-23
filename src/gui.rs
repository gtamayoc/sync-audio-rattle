//! Native Win32 desktop UI for `sync-audio-rattle` in Spanish.

#[cfg(windows)]
pub fn run() -> windows::core::Result<()> {
    use crate::calibration;
    use crate::config::{self, AppConfig, DeviceConfig, RoutingMode};
    use crate::engine::{AudioEngine, TargetState};
    use crate::wasapi::{self, AudioEndpoint};
    use std::sync::{Mutex, OnceLock};
    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::Graphics::Gdi::{COLOR_BTNFACE, HBRUSH};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::*;

    const CONFIG_PATH: &str = "sync-audio.ini";
    const TIMER_ID: usize = 1;
    const MAX_ROWS: usize = 8;

    const ID_MODE_LOOPBACK: usize = 1001;
    const ID_MODE_DUAL: usize = 1002;
    const ID_BTN_START: usize = 1003;
    const ID_BTN_STOP: usize = 1004;
    const ID_BTN_RESYNC: usize = 1005;
    const ID_BTN_CALIBRATE: usize = 1006;
    const ID_BTN_REFRESH: usize = 1007;
    const ID_STATUS_BAR: usize = 1008;
    const ID_VIRTUAL_INFO: usize = 1009;
    const ID_VIRTUAL_COMBO: usize = 1010;

    const ID_CHK_BASE: usize = 2000;
    const ID_NAME_BASE: usize = 2100;
    const ID_OFFSET_BASE: usize = 2200;
    const ID_GAIN_BASE: usize = 2300;
    const ID_PHASE_BASE: usize = 2400;
    const ID_TONE_BASE: usize = 2500;
    const ID_STATS_BASE: usize = 2600;

    struct UiState {
        endpoints: Vec<AudioEndpoint>,
        config: AppConfig,
        engine: Option<AudioEngine>,
        last_cal_msg: String,
    }

    static STATE: OnceLock<Mutex<UiState>> = OnceLock::new();
    static CLASS: OnceLock<()> = OnceLock::new();

    fn state() -> &'static Mutex<UiState> {
        STATE.get_or_init(|| {
            let config = config::load(CONFIG_PATH).unwrap_or_default();
            Mutex::new(UiState {
                endpoints: Vec::new(),
                config,
                engine: None,
                last_cal_msg: "Listo. Selecciona tus dispositivos USB y USB+Jack.".to_owned(),
            })
        })
    }

    fn to_wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(Some(0)).collect()
    }

    unsafe fn set_text(hwnd: HWND, id: usize, text: &str) {
        if let Ok(ctrl) = GetDlgItem(Some(hwnd), id as i32) {
            let w = to_wide(text);
            let _ = SetWindowTextW(ctrl, PCWSTR(w.as_ptr()));
        }
    }

    unsafe fn get_text(hwnd: HWND, id: usize) -> String {
        let Ok(ctrl) = GetDlgItem(Some(hwnd), id as i32) else {
            return String::new();
        };
        let mut buf = [0_u16; 64];
        let len = GetWindowTextW(ctrl, &mut buf);
        String::from_utf16_lossy(&buf[..len.max(0) as usize])
    }

    unsafe fn is_checked(hwnd: HWND, id: usize) -> bool {
        let Ok(ctrl) = GetDlgItem(Some(hwnd), id as i32) else {
            return false;
        };
        SendMessageW(ctrl, BM_GETCHECK, Some(WPARAM(0)), Some(LPARAM(0))).0 == 1
    }

    unsafe fn set_checked(hwnd: HWND, id: usize, checked: bool) {
        if let Ok(ctrl) = GetDlgItem(Some(hwnd), id as i32) {
            SendMessageW(
                ctrl,
                BM_SETCHECK,
                Some(WPARAM(usize::from(checked))),
                Some(LPARAM(0)),
            );
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "thin wrapper around Win32 CreateWindowExW layout parameters"
    )]
    unsafe fn make_ctrl(
        hwnd: HWND,
        class: PCWSTR,
        text: &str,
        style: WINDOW_STYLE,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        id: usize,
    ) {
        let wtext = to_wide(text);
        let _ = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            PCWSTR(wtext.as_ptr()),
            style,
            x,
            y,
            w,
            h,
            Some(hwnd),
            Some(HMENU(id as _)),
            Some(HINSTANCE::default()),
            None,
        );
    }

    unsafe fn rebuild_device_rows(hwnd: HWND) {
        // Destroy previous dynamic row controls only.
        for i in 0..MAX_ROWS {
            for base in [
                ID_CHK_BASE,
                ID_NAME_BASE,
                ID_OFFSET_BASE,
                ID_GAIN_BASE,
                ID_PHASE_BASE,
                ID_TONE_BASE,
                ID_STATS_BASE,
            ] {
                if let Ok(ctrl) = GetDlgItem(Some(hwnd), (base + i) as i32) {
                    let _ = DestroyWindow(ctrl);
                }
            }
        }

        let endpoints = wasapi::list_render_devices().unwrap_or_default();
        let preferred_vc = wasapi::pick_preferred_virtual_cable(&endpoints);
        let virtual_hint = preferred_vc
            .map(|e| format!("Fuente virtual Dual-Out: {}", e.name))
            .unwrap_or_else(|| "Cable virtual: no detectado (usa Loopback o instala VB-Cable)".to_owned());
        set_text(hwnd, ID_VIRTUAL_INFO, &virtual_hint);

        let mut st = state().lock().expect("ui state poisoned");
        let saved_is_16ch = st
            .config
            .virtual_source_id
            .as_deref()
            .and_then(|id| endpoints.iter().find(|e| e.id == id))
            .map(|e| e.name.to_ascii_lowercase().contains("16ch"))
            .unwrap_or(false);
        if st.config.virtual_source_id.is_none() || saved_is_16ch {
            if let Some(vc) = preferred_vc {
                st.config.virtual_source_id = Some(vc.id.clone());
            }
        }
        st.endpoints = endpoints;

        if let Ok(combo) = GetDlgItem(Some(hwnd), ID_VIRTUAL_COMBO as i32) {
            SendMessageW(combo, CB_RESETCONTENT, Some(WPARAM(0)), Some(LPARAM(0)));
            let mut selected_idx = 0_usize;
            for (i, ep) in st.endpoints.iter().enumerate() {
                let tag = if ep.is_virtual_cable { " [Virtual]" } else { "" };
                let wlabel = to_wide(&format!("{}{tag}", ep.name));
                SendMessageW(
                    combo,
                    CB_ADDSTRING,
                    Some(WPARAM(0)),
                    Some(LPARAM(wlabel.as_ptr() as isize)),
                );
                if st.config.virtual_source_id.as_deref() == Some(ep.id.as_str()) {
                    selected_idx = i;
                }
            }
            if !st.endpoints.is_empty() {
                SendMessageW(
                    combo,
                    CB_SETCURSEL,
                    Some(WPARAM(selected_idx)),
                    Some(LPARAM(0)),
                );
            }
        }

        set_checked(hwnd, ID_MODE_LOOPBACK, st.config.mode == RoutingMode::Loopback);
        set_checked(hwnd, ID_MODE_DUAL, st.config.mode == RoutingMode::DualOutVirtual);

        for (i, ep) in st.endpoints.iter().take(MAX_ROWS).enumerate() {
            let y = 136 + (i as i32) * 52;
            let saved = st.config.find_device(&ep.id);
            let selected = saved.map(|d| d.selected).unwrap_or(false);
            let offset = saved.map(|d| d.offset_ms).unwrap_or(0.0);
            let gain = saved.map(|d| d.gain).unwrap_or(1.0);
            let phase = saved.map(|d| d.invert_phase).unwrap_or(false);

            let tag = if ep.is_default {
                " [Default]"
            } else if ep.is_virtual_cable {
                " [Virtual]"
            } else {
                ""
            };
            let label = format!("{}{}", ep.name, tag);

            make_ctrl(
                hwnd,
                w!("BUTTON"),
                "",
                WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | BS_AUTOCHECKBOX as u32),
                16,
                y + 2,
                22,
                20,
                ID_CHK_BASE + i,
            );
            set_checked(hwnd, ID_CHK_BASE + i, selected);

            make_ctrl(
                hwnd,
                w!("STATIC"),
                &label,
                WS_CHILD | WS_VISIBLE,
                42,
                y + 4,
                340,
                20,
                ID_NAME_BASE + i,
            );
            make_ctrl(
                hwnd,
                w!("EDIT"),
                &format!("{offset:.1}"),
                WS_CHILD | WS_VISIBLE | WS_BORDER,
                390,
                y,
                70,
                24,
                ID_OFFSET_BASE + i,
            );
            make_ctrl(
                hwnd,
                w!("EDIT"),
                &format!("{gain:.2}"),
                WS_CHILD | WS_VISIBLE | WS_BORDER,
                470,
                y,
                60,
                24,
                ID_GAIN_BASE + i,
            );
            make_ctrl(
                hwnd,
                w!("BUTTON"),
                "Inv",
                WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | BS_AUTOCHECKBOX as u32),
                542,
                y + 2,
                48,
                20,
                ID_PHASE_BASE + i,
            );
            set_checked(hwnd, ID_PHASE_BASE + i, phase);

            make_ctrl(
                hwnd,
                w!("BUTTON"),
                "Probar",
                WS_CHILD | WS_VISIBLE,
                600,
                y,
                68,
                24,
                ID_TONE_BASE + i,
            );

            make_ctrl(
                hwnd,
                w!("STATIC"),
                "En espera",
                WS_CHILD | WS_VISIBLE,
                42,
                y + 26,
                620,
                18,
                ID_STATS_BASE + i,
            );
        }
    }

    unsafe fn collect_and_save_config(hwnd: HWND) -> AppConfig {
        let mut st = state().lock().expect("ui state poisoned");
        st.config.mode = if is_checked(hwnd, ID_MODE_DUAL) {
            RoutingMode::DualOutVirtual
        } else {
            RoutingMode::Loopback
        };
        if let Ok(combo) = GetDlgItem(Some(hwnd), ID_VIRTUAL_COMBO as i32) {
            let sel = SendMessageW(combo, CB_GETCURSEL, Some(WPARAM(0)), Some(LPARAM(0))).0;
            if sel >= 0 {
                if let Some(ep) = st.endpoints.get(sel as usize) {
                    st.config.virtual_source_id = Some(ep.id.clone());
                }
            }
        }

        let mut updates = Vec::new();
        for (i, ep) in st.endpoints.iter().take(MAX_ROWS).enumerate() {
            let selected = is_checked(hwnd, ID_CHK_BASE + i);
            let offset_ms = get_text(hwnd, ID_OFFSET_BASE + i)
                .trim()
                .parse::<f32>()
                .unwrap_or(0.0)
                .clamp(0.0, 500.0);
            let gain = get_text(hwnd, ID_GAIN_BASE + i)
                .trim()
                .parse::<f32>()
                .unwrap_or(1.0)
                .clamp(0.0, 4.0);
            let invert_phase = is_checked(hwnd, ID_PHASE_BASE + i);
            let mut dev = DeviceConfig::new(&ep.id, &ep.name);
            dev.selected = selected;
            dev.offset_ms = offset_ms;
            dev.gain = gain;
            dev.invert_phase = invert_phase;
            updates.push(dev);
        }
        for dev in updates {
            st.config.upsert_device(dev);
        }

        let _ = config::save(CONFIG_PATH, &st.config);
        let cfg = st.config.clone();
        if let Some(ref engine) = st.engine {
            engine.update_config(cfg.clone());
        }
        cfg
    }

    unsafe fn refresh_telemetry(hwnd: HWND) {
        let st = state().lock().expect("ui state poisoned");
        let (running, telem) = match st.engine {
            Some(ref eng) => (true, Some(eng.telemetry())),
            None => (false, None),
        };

        let mut any_ram_lock = false;
        if let Some(ref t) = telem {
            for (i, ep) in st.endpoints.iter().take(MAX_ROWS).enumerate() {
                if let Some(ts) = t.targets.iter().find(|x| x.id == ep.id) {
                    if ts.stats.ram_locked {
                        any_ram_lock = true;
                    }
                    let txt = match ts.state {
                        TargetState::Playing => format!(
                            "Activo ({}) | Lat: {:.1} ms (obj {:.1}) | Err: {:+.2} ms | Drift: {:+.1} ppm | HW: {:+.1} ppm | Resync: {} | UR: {}",
                            ts.format,
                            ts.stats.latency_ms,
                            ts.stats.target_ms,
                            ts.stats.error_ms,
                            ts.stats.drift_ppm,
                            ts.stats.hw_drift_ppm,
                            ts.stats.resyncs,
                            ts.stats.underruns
                        ),
                        TargetState::IsSource => "Fuente principal (reproducción directa)".to_owned(),
                        TargetState::Reopening => "Reconectando dispositivo...".to_owned(),
                        TargetState::Error => match ts.last_error {
                            Some(ref e) => format!("Error: {e}"),
                            None => "Error al abrir el dispositivo".to_owned(),
                        },
                        TargetState::Idle => "En espera".to_owned(),
                    };
                    set_text(hwnd, ID_STATS_BASE + i, &txt);
                } else if t.source_id == ep.id && t.capturing {
                    set_text(
                        hwnd,
                        ID_STATS_BASE + i,
                        &format!("Fuente capturada ({})", t.source_format),
                    );
                } else {
                    set_text(hwnd, ID_STATS_BASE + i, "Inactivo");
                }
            }
        }

        let mode_label = match st.config.mode {
            RoutingMode::Loopback => "Loopback directo",
            RoutingMode::DualOutVirtual => "Dual-Out (cable virtual)",
        };
        let status = if running {
            let err_note = telem
                .as_ref()
                .and_then(|t| t.source_error.as_deref())
                .map(|e| format!(" | Fuente: {e}"))
                .unwrap_or_default();
            let skew_note = telem
                .as_ref()
                .filter(|t| t.targets.iter().filter(|x| x.state == TargetState::Playing).count() >= 2)
                .map(|t| format!(" | Desfase A↔B: {:.2} ms", t.max_skew_ms))
                .unwrap_or_default();
            format!(
                "EJECUTANDO | Modo: {mode_label}{skew_note} | MMCSS: Pro Audio | RAM Lock: {}{} | {}",
                if any_ram_lock { "OK" } else { "Off" },
                err_note,
                st.last_cal_msg
            )
        } else {
            format!("DETENIDO | Modo: {mode_label} | {}", st.last_cal_msg)
        };
        set_text(hwnd, ID_STATUS_BAR, &status);
    }

    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match msg {
            WM_CREATE => {
                // Routing mode radios
                make_ctrl(
                    hwnd,
                    w!("BUTTON"),
                    "Loopback directo (sin cable virtual)",
                    WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | BS_AUTORADIOBUTTON as u32),
                    16,
                    12,
                    250,
                    22,
                    ID_MODE_LOOPBACK,
                );
                make_ctrl(
                    hwnd,
                    w!("BUTTON"),
                    "Dual-Out (cable virtual -> 0 ms reales)",
                    WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | BS_AUTORADIOBUTTON as u32),
                    276,
                    12,
                    290,
                    22,
                    ID_MODE_DUAL,
                );
                make_ctrl(
                    hwnd,
                    w!("STATIC"),
                    "",
                    WS_CHILD | WS_VISIBLE,
                    16,
                    38,
                    310,
                    20,
                    ID_VIRTUAL_INFO,
                );
                make_ctrl(
                    hwnd,
                    w!("COMBOBOX"),
                    "",
                    WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | CBS_DROPDOWNLIST as u32 | WS_VSCROLL.0),
                    330,
                    34,
                    340,
                    180,
                    ID_VIRTUAL_COMBO,
                );

                // Action buttons
                make_ctrl(hwnd, w!("BUTTON"), "Iniciar", WS_CHILD | WS_VISIBLE, 16, 66, 95, 30, ID_BTN_START);
                make_ctrl(hwnd, w!("BUTTON"), "Detener", WS_CHILD | WS_VISIBLE, 120, 66, 95, 30, ID_BTN_STOP);
                make_ctrl(hwnd, w!("BUTTON"), "Recalibrar ahora", WS_CHILD | WS_VISIBLE, 224, 66, 135, 30, ID_BTN_RESYNC);
                make_ctrl(hwnd, w!("BUTTON"), "Auto-Calibrar (Mic)", WS_CHILD | WS_VISIBLE, 368, 66, 150, 30, ID_BTN_CALIBRATE);
                make_ctrl(hwnd, w!("BUTTON"), "Actualizar", WS_CHILD | WS_VISIBLE, 528, 66, 100, 30, ID_BTN_REFRESH);

                // Table header
                make_ctrl(hwnd, w!("STATIC"), "Usar   Dispositivo de salida", WS_CHILD | WS_VISIBLE, 16, 110, 360, 20, 1100);
                make_ctrl(hwnd, w!("STATIC"), "Offset ms", WS_CHILD | WS_VISIBLE, 390, 110, 70, 20, 1101);
                make_ctrl(hwnd, w!("STATIC"), "Gain", WS_CHILD | WS_VISIBLE, 470, 110, 60, 20, 1102);
                make_ctrl(hwnd, w!("STATIC"), "Fase", WS_CHILD | WS_VISIBLE, 542, 110, 48, 20, 1103);
                make_ctrl(hwnd, w!("STATIC"), "Test", WS_CHILD | WS_VISIBLE, 600, 110, 68, 20, 1104);

                // Status bar
                make_ctrl(hwnd, w!("STATIC"), "Listo", WS_CHILD | WS_VISIBLE, 16, 560, 680, 36, ID_STATUS_BAR);

                rebuild_device_rows(hwnd);
                let _ = SetTimer(Some(hwnd), TIMER_ID, 250, None);
                LRESULT(0)
            }
            WM_TIMER if wparam.0 == TIMER_ID => {
                refresh_telemetry(hwnd);
                LRESULT(0)
            }
            WM_COMMAND => {
                let id = wparam.0 & 0xffff;
                let code = ((wparam.0 >> 16) & 0xffff) as u32;
                if id == ID_BTN_REFRESH {
                    rebuild_device_rows(hwnd);
                } else if id == ID_BTN_START {
                    let cfg = collect_and_save_config(hwnd);
                    let mut st = state().lock().expect("ui state poisoned");
                    if st.engine.is_none() {
                        match AudioEngine::start(cfg) {
                            Ok(eng) => {
                                st.engine = Some(eng);
                                st.last_cal_msg = "Motor iniciado.".to_owned();
                            }
                            Err(err) => {
                                st.last_cal_msg = format!("Error al iniciar: {err}");
                            }
                        }
                    }
                } else if id == ID_BTN_STOP {
                    let mut st = state().lock().expect("ui state poisoned");
                    if let Some(mut eng) = st.engine.take() {
                        eng.stop();
                        st.last_cal_msg = "Motor detenido.".to_owned();
                    }
                } else if id == ID_BTN_RESYNC {
                    if let Ok(mut st) = state().lock() {
                        if let Some(ref eng) = st.engine {
                            eng.force_resync();
                            st.last_cal_msg = "Recalibración instantánea aplicada.".to_owned();
                        }
                    }
                    refresh_telemetry(hwnd);
                } else if id == ID_BTN_CALIBRATE {
                    let cfg = collect_and_save_config(hwnd);
                    let selected: Vec<DeviceConfig> =
                        cfg.devices.into_iter().filter(|d| d.selected).collect();
                    if selected.len() < 2 {
                        if let Ok(mut st) = state().lock() {
                            st.last_cal_msg =
                                "Marca al menos 2 dispositivos para auto-calibrar con micrófono."
                                    .to_owned();
                        }
                    } else {
                        let a_id = selected[0].id.clone();
                        let b_id = selected[1].id.clone();
                        let a_name = selected[0].name.clone();
                        let b_name = selected[1].name.clone();
                        let mic_id = cfg.mic_device_id.clone();
                        if let Ok(mut st) = state().lock() {
                            st.last_cal_msg = "Calibrando con micrófono...".to_owned();
                        }
                        std::thread::spawn(move || {
                            let msg = match calibration::calibrate_two_devices(
                                &a_id,
                                &b_id,
                                mic_id.as_deref(),
                            ) {
                                Ok(report) => {
                                    if let Ok(mut st) = state().lock() {
                                        if let Some(da) =
                                            st.config.devices.iter_mut().find(|d| d.id == a_id)
                                        {
                                            da.offset_ms =
                                                report.pair.recommended_offset_a_ms as f32;
                                        }
                                        if let Some(db) =
                                            st.config.devices.iter_mut().find(|d| d.id == b_id)
                                        {
                                            db.offset_ms =
                                                report.pair.recommended_offset_b_ms as f32;
                                        }
                                        let _ = config::save(CONFIG_PATH, &st.config);
                                        if let Some(ref eng) = st.engine {
                                            eng.update_config(st.config.clone());
                                        }
                                    }
                                    format!(
                                        "Calibrado: {a_name} ({:.1} ms) vs {b_name} ({:.1} ms) -> offset A={:.1} ms, B={:.1} ms",
                                        report.pair.device_a_ms,
                                        report.pair.device_b_ms,
                                        report.pair.recommended_offset_a_ms,
                                        report.pair.recommended_offset_b_ms
                                    )
                                }
                                Err(err) => format!("Calibración fallida: {err:?}"),
                            };
                            if let Ok(mut st) = state().lock() {
                                st.last_cal_msg = msg;
                            }
                        });
                    }
                } else if (ID_TONE_BASE..ID_TONE_BASE + MAX_ROWS).contains(&id) {
                    let idx = id - ID_TONE_BASE;
                    let dev_id = state()
                        .lock()
                        .ok()
                        .and_then(|s| s.endpoints.get(idx).map(|e| e.id.clone()));
                    if let Some(target_id) = dev_id {
                        std::thread::spawn(move || {
                            let _ = wasapi::play_test_tone(&target_id);
                        });
                    }
                } else if id == ID_MODE_LOOPBACK
                    || id == ID_MODE_DUAL
                    || (id == ID_VIRTUAL_COMBO && code == CBN_SELCHANGE)
                    || (ID_CHK_BASE..ID_CHK_BASE + MAX_ROWS).contains(&id)
                    || (ID_PHASE_BASE..ID_PHASE_BASE + MAX_ROWS).contains(&id)
                    || ((ID_OFFSET_BASE..ID_OFFSET_BASE + MAX_ROWS).contains(&id)
                        && code == EN_KILLFOCUS)
                    || ((ID_GAIN_BASE..ID_GAIN_BASE + MAX_ROWS).contains(&id)
                        && code == EN_KILLFOCUS)
                {
                    let _ = collect_and_save_config(hwnd);
                }
                LRESULT(0)
            }
            WM_DESTROY => {
                let _ = KillTimer(Some(hwnd), TIMER_ID);
                if let Ok(mut st) = state().lock() {
                    if let Some(mut eng) = st.engine.take() {
                        eng.stop();
                    }
                }
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }

    unsafe {
        CLASS.get_or_init(|| {
            let instance = GetModuleHandleW(None).unwrap_or_default();
            let class = WNDCLASSW {
                hInstance: HINSTANCE(instance.0),
                lpszClassName: w!("SyncAudioRattleWnd"),
                lpfnWndProc: Some(wnd_proc),
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                hbrBackground: HBRUSH((COLOR_BTNFACE.0 + 1) as usize as *mut core::ffi::c_void),
                ..Default::default()
            };
            let _ = RegisterClassW(&class);
        });

        let instance = GetModuleHandleW(None)?;
        let _hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("SyncAudioRattleWnd"),
            w!("SyncAudio Rattle — Sincronizador USB + Jack"),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            720,
            640,
            None,
            None,
            Some(HINSTANCE(instance.0)),
            None,
        )?;

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        Ok(())
    }
}

#[cfg(not(windows))]
pub fn run() -> Result<(), &'static str> {
    Err("GUI is only available on Windows")
}
