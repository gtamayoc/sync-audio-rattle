//! Native Win32 desktop UI for `sync-audio-rattle` in Spanish.

const MAX_ROWS: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct UiLayout {
    dual_out_visible: bool,
    actions_y: i32,
    header_y: i32,
    rows_start_y: i32,
    row_pitch: i32,
    status_y: i32,
    window_width: i32,
    window_height: i32,
}

impl UiLayout {
    const WINDOW_WIDTH: i32 = 720;
    const ROW_PITCH: i32 = 52;
    const TOP_MARGIN: i32 = 12;
    const DUAL_OUT_BAND_HEIGHT: i32 = 54;

    const fn for_dual_out(visible: bool) -> Self {
        let actions_y = if visible {
            Self::TOP_MARGIN + Self::DUAL_OUT_BAND_HEIGHT
        } else {
            Self::TOP_MARGIN
        };
        let header_y = actions_y + 44;
        let rows_start_y = header_y + 26;
        let status_y = rows_start_y + (MAX_ROWS as i32) * Self::ROW_PITCH + 8;
        let window_height = status_y + 116;
        Self {
            dual_out_visible: visible,
            actions_y,
            header_y,
            rows_start_y,
            row_pitch: Self::ROW_PITCH,
            status_y,
            window_width: Self::WINDOW_WIDTH,
            window_height,
        }
    }

    const fn row_y(&self, index: usize) -> i32 {
        self.rows_start_y + (index as i32) * self.row_pitch
    }
}

#[cfg(windows)]
pub fn run() -> windows::core::Result<()> {
    use crate::calibration;
    use crate::config::{self, AppConfig, DeviceConfig, RoutingMode};
    use crate::engine::{AudioEngine, TargetState};
    use crate::wasapi::{self, AudioEndpoint};
    use std::sync::{Mutex, OnceLock};
    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows::Win32::Graphics::Gdi::{InvalidateRect, COLOR_BTNFACE, HBRUSH};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::*;

    const CONFIG_PATH: &str = "sync-audio.ini";
    const TIMER_ID: usize = 1;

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
    const ID_MENU_ENABLE_DUAL_OUT: usize = 1011;

    const ID_HDR_DEVICE: usize = 1100;
    const ID_HDR_OFFSET: usize = 1101;
    const ID_HDR_GAIN: usize = 1102;
    const ID_HDR_PHASE: usize = 1103;
    const ID_HDR_TEST: usize = 1104;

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
        dual_out_enabled: bool,
    }

    static STATE: OnceLock<Mutex<UiState>> = OnceLock::new();
    static CLASS: OnceLock<()> = OnceLock::new();

    fn state() -> &'static Mutex<UiState> {
        STATE.get_or_init(|| {
            let mut config = config::load(CONFIG_PATH).unwrap_or_default();
            config.mode = RoutingMode::Loopback;
            Mutex::new(UiState {
                endpoints: Vec::new(),
                config,
                engine: None,
                last_cal_msg: "Listo. Selecciona tus dispositivos USB y USB+Jack.".to_owned(),
                dual_out_enabled: false,
            })
        })
    }

    unsafe fn move_ctrl(hwnd: HWND, id: usize, x: i32, y: i32, w: i32, h: i32) {
        if let Ok(ctrl) = GetDlgItem(Some(hwnd), id as i32) {
            let _ = MoveWindow(ctrl, x, y, w, h, true);
        }
    }

    fn apply_layout(hwnd: HWND, visible: bool) {
        let layout = UiLayout::for_dual_out(visible);
        let cmd = if visible { SW_SHOW } else { SW_HIDE };
        unsafe {
            for id in [
                ID_MODE_LOOPBACK,
                ID_MODE_DUAL,
                ID_VIRTUAL_INFO,
                ID_VIRTUAL_COMBO,
            ] {
                if let Ok(ctrl) = GetDlgItem(Some(hwnd), id as i32) {
                    let _ = ShowWindow(ctrl, cmd);
                }
            }

            // Action buttons
            move_ctrl(hwnd, ID_BTN_START, 16, layout.actions_y, 95, 30);
            move_ctrl(hwnd, ID_BTN_STOP, 120, layout.actions_y, 95, 30);
            move_ctrl(hwnd, ID_BTN_RESYNC, 224, layout.actions_y, 135, 30);
            move_ctrl(hwnd, ID_BTN_CALIBRATE, 368, layout.actions_y, 150, 30);
            move_ctrl(hwnd, ID_BTN_REFRESH, 528, layout.actions_y, 100, 30);

            // Table headers
            move_ctrl(hwnd, ID_HDR_DEVICE, 16, layout.header_y, 360, 20);
            move_ctrl(hwnd, ID_HDR_OFFSET, 390, layout.header_y, 70, 20);
            move_ctrl(hwnd, ID_HDR_GAIN, 470, layout.header_y, 60, 20);
            move_ctrl(hwnd, ID_HDR_PHASE, 542, layout.header_y, 48, 20);
            move_ctrl(hwnd, ID_HDR_TEST, 600, layout.header_y, 68, 20);

            // Dynamic device rows
            for i in 0..MAX_ROWS {
                let y = layout.row_y(i);
                move_ctrl(hwnd, ID_CHK_BASE + i, 16, y + 2, 22, 20);
                move_ctrl(hwnd, ID_NAME_BASE + i, 42, y + 4, 340, 20);
                move_ctrl(hwnd, ID_OFFSET_BASE + i, 390, y, 70, 24);
                move_ctrl(hwnd, ID_GAIN_BASE + i, 470, y, 60, 24);
                move_ctrl(hwnd, ID_PHASE_BASE + i, 542, y + 2, 48, 20);
                move_ctrl(hwnd, ID_TONE_BASE + i, 600, y, 68, 24);
                move_ctrl(hwnd, ID_STATS_BASE + i, 42, y + 26, 620, 18);
            }

            // Status bar
            move_ctrl(hwnd, ID_STATUS_BAR, 16, layout.status_y, 680, 36);

            let mut rect = RECT::default();
            let width = if GetWindowRect(hwnd, &mut rect).is_ok() {
                rect.right - rect.left
            } else {
                layout.window_width
            };
            let _ = SetWindowPos(
                hwnd,
                None,
                0,
                0,
                width,
                layout.window_height,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
            let _ = InvalidateRect(Some(hwnd), None, true);
        }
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
        let virtual_hint = if preferred_vc.is_some() {
            "Fuente virtual Dual-Out:".to_owned()
        } else {
            "Cable virtual: no detectado (usa Loopback)".to_owned()
        };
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
                let tag = if ep.is_virtual_cable {
                    " [Virtual]"
                } else {
                    ""
                };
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

        set_checked(
            hwnd,
            ID_MODE_LOOPBACK,
            st.config.mode == RoutingMode::Loopback,
        );
        set_checked(
            hwnd,
            ID_MODE_DUAL,
            st.config.mode == RoutingMode::DualOutVirtual,
        );

        let layout = UiLayout::for_dual_out(st.dual_out_enabled);
        for (i, ep) in st.endpoints.iter().take(MAX_ROWS).enumerate() {
            let y = layout.row_y(i);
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
                .filter(|t| {
                    t.targets
                        .iter()
                        .filter(|x| x.state == TargetState::Playing)
                        .count()
                        >= 2
                })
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
                unsafe {
                    if let (Ok(menubar), Ok(settings_menu)) = (CreateMenu(), CreatePopupMenu()) {
                        let _ = AppendMenuW(
                            settings_menu,
                            MF_STRING | MF_UNCHECKED,
                            ID_MENU_ENABLE_DUAL_OUT,
                            w!("Habilitar modo Dual-Out (experimental)"),
                        );
                        let _ =
                            AppendMenuW(menubar, MF_POPUP, settings_menu.0 as usize, w!("Ajustes"));
                        let _ = SetMenu(hwnd, Some(menubar));
                    }
                }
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
                    WINDOW_STYLE(
                        WS_CHILD.0 | WS_VISIBLE.0 | CBS_DROPDOWNLIST as u32 | WS_VSCROLL.0,
                    ),
                    330,
                    34,
                    340,
                    180,
                    ID_VIRTUAL_COMBO,
                );

                let layout = UiLayout::for_dual_out(false);

                // Action buttons
                make_ctrl(
                    hwnd,
                    w!("BUTTON"),
                    "Iniciar",
                    WS_CHILD | WS_VISIBLE,
                    16,
                    layout.actions_y,
                    95,
                    30,
                    ID_BTN_START,
                );
                make_ctrl(
                    hwnd,
                    w!("BUTTON"),
                    "Detener",
                    WS_CHILD | WS_VISIBLE,
                    120,
                    layout.actions_y,
                    95,
                    30,
                    ID_BTN_STOP,
                );
                make_ctrl(
                    hwnd,
                    w!("BUTTON"),
                    "Recalibrar ahora",
                    WS_CHILD | WS_VISIBLE,
                    224,
                    layout.actions_y,
                    135,
                    30,
                    ID_BTN_RESYNC,
                );
                make_ctrl(
                    hwnd,
                    w!("BUTTON"),
                    "Auto-Calibrar (Mic)",
                    WS_CHILD | WS_VISIBLE,
                    368,
                    layout.actions_y,
                    150,
                    30,
                    ID_BTN_CALIBRATE,
                );
                make_ctrl(
                    hwnd,
                    w!("BUTTON"),
                    "Actualizar",
                    WS_CHILD | WS_VISIBLE,
                    528,
                    layout.actions_y,
                    100,
                    30,
                    ID_BTN_REFRESH,
                );

                // Table header
                make_ctrl(
                    hwnd,
                    w!("STATIC"),
                    "Usar   Dispositivo de salida",
                    WS_CHILD | WS_VISIBLE,
                    16,
                    layout.header_y,
                    360,
                    20,
                    ID_HDR_DEVICE,
                );
                make_ctrl(
                    hwnd,
                    w!("STATIC"),
                    "Offset ms",
                    WS_CHILD | WS_VISIBLE,
                    390,
                    layout.header_y,
                    70,
                    20,
                    ID_HDR_OFFSET,
                );
                make_ctrl(
                    hwnd,
                    w!("STATIC"),
                    "Gain",
                    WS_CHILD | WS_VISIBLE,
                    470,
                    layout.header_y,
                    60,
                    20,
                    ID_HDR_GAIN,
                );
                make_ctrl(
                    hwnd,
                    w!("STATIC"),
                    "Fase",
                    WS_CHILD | WS_VISIBLE,
                    542,
                    layout.header_y,
                    48,
                    20,
                    ID_HDR_PHASE,
                );
                make_ctrl(
                    hwnd,
                    w!("STATIC"),
                    "Test",
                    WS_CHILD | WS_VISIBLE,
                    600,
                    layout.header_y,
                    68,
                    20,
                    ID_HDR_TEST,
                );

                // Status bar
                make_ctrl(
                    hwnd,
                    w!("STATIC"),
                    "Listo",
                    WS_CHILD | WS_VISIBLE,
                    16,
                    layout.status_y,
                    680,
                    36,
                    ID_STATUS_BAR,
                );

                rebuild_device_rows(hwnd);
                let _ = SetTimer(Some(hwnd), TIMER_ID, 250, None);
                apply_layout(hwnd, false);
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
                } else if id == ID_MENU_ENABLE_DUAL_OUT {
                    let enabled = if let Ok(mut st) = state().lock() {
                        st.dual_out_enabled = !st.dual_out_enabled;
                        if !st.dual_out_enabled && st.config.mode == RoutingMode::DualOutVirtual {
                            st.config.mode = RoutingMode::Loopback;
                            set_checked(hwnd, ID_MODE_LOOPBACK, true);
                            set_checked(hwnd, ID_MODE_DUAL, false);
                            let _ = config::save(CONFIG_PATH, &st.config);
                        }
                        st.dual_out_enabled
                    } else {
                        false
                    };
                    unsafe {
                        let menu = GetMenu(hwnd);
                        if !menu.is_invalid() {
                            let flag = if enabled {
                                MF_CHECKED.0
                            } else {
                                MF_UNCHECKED.0
                            };
                            let _ = CheckMenuItem(
                                menu,
                                ID_MENU_ENABLE_DUAL_OUT as u32,
                                MF_BYCOMMAND.0 | flag,
                            );
                        }
                    }
                    apply_layout(hwnd, enabled);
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
        let initial = UiLayout::for_dual_out(false);
        let _hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("SyncAudioRattleWnd"),
            w!("SyncAudio Rattle — Sincronizador USB + Jack"),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            initial.window_width,
            initial.window_height,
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

#[cfg(test)]
mod tests {
    use super::{UiLayout, MAX_ROWS};

    #[test]
    fn hidden_dual_out_layout_removes_top_gap() {
        let layout = UiLayout::for_dual_out(false);
        assert!(!layout.dual_out_visible);
        assert_eq!(layout.actions_y, 12);
        assert_eq!(layout.header_y, 56);
        assert_eq!(layout.rows_start_y, 82);
        assert_eq!(layout.row_y(0), 82);
        assert_eq!(layout.status_y, 506);
        assert!(layout.window_height > layout.status_y + 36);
    }

    #[test]
    fn visible_dual_out_layout_clears_dual_out_band_and_shifts_uniformly() {
        let hidden = UiLayout::for_dual_out(false);
        let visible = UiLayout::for_dual_out(true);
        let shift = UiLayout::DUAL_OUT_BAND_HEIGHT;

        assert!(visible.dual_out_visible);
        assert_eq!(visible.actions_y, 66);
        assert!(visible.actions_y >= 62);
        assert_eq!(visible.actions_y - hidden.actions_y, shift);
        assert_eq!(visible.header_y - hidden.header_y, shift);
        assert_eq!(visible.rows_start_y - hidden.rows_start_y, shift);
        assert_eq!(visible.status_y - hidden.status_y, shift);
        assert_eq!(visible.window_height - hidden.window_height, shift);

        for i in 0..MAX_ROWS {
            assert_eq!(visible.row_y(i) - hidden.row_y(i), shift);
        }
        let last_row_bottom = visible.row_y(MAX_ROWS - 1) + 26 + 18;
        assert!(visible.status_y >= last_row_bottom);
    }
}
