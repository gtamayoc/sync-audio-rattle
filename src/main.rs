//! CLI and desktop entry point for `sync-audio-rattle`.
#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

#[cfg(windows)]
fn print_help() {
    println!(
        "SyncAudio Rattle - Sincronizador de audio USB + Jack (WASAPI)\n\
         \n\
         Uso:\n\
           sync-audio-rattle [--gui]                 Abre la interfaz grafica\n\
           sync-audio-rattle --list                  Lista salidas y microfonos WASAPI\n\
           sync-audio-rattle --tone <idx>            Reproduce tono de prueba en una salida\n\
           sync-audio-rattle --run [--mode loopback|dual] [--seconds N]\n\
           sync-audio-rattle --calibrate <a> <b> [--mic <idx>]\n\
           sync-audio-rattle --version               Muestra la version actual\n\
           sync-audio-rattle --help                  Muestra esta ayuda"
    );
}

#[cfg(windows)]
fn run_cli() -> Result<(), Box<dyn std::error::Error>> {
    use std::time::{Duration, Instant};
    use sync_audio_rattle::config::{self, RoutingMode};
    use sync_audio_rattle::engine::AudioEngine;
    use sync_audio_rattle::{calibration, wasapi};

    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || args.iter().any(|a| a == "--gui") {
        sync_audio_rattle::gui::run()?;
        return Ok(());
    }
    unsafe {
        let _ = windows::Win32::System::Console::AttachConsole(
            windows::Win32::System::Console::ATTACH_PARENT_PROCESS,
        );
    }
    if args.iter().any(|a| a == "--help" || a == "-h") {
        print_help();
        return Ok(());
    }
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("sync-audio-rattle {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    if args.iter().any(|a| a == "--list") {
        let outputs = wasapi::list_render_devices()?;
        println!("=== Dispositivos de SALIDA ({}) ===", outputs.len());
        for (i, d) in outputs.iter().enumerate() {
            let mut tags = String::new();
            if d.is_default {
                tags.push_str(" [default]");
            }
            if d.is_virtual_cable {
                tags.push_str(" [virtual]");
            }
            println!("  {i}: {}{tags}\n     {}", d.name, d.id);
        }
        match wasapi::list_capture_devices() {
            Ok(mics) => {
                println!(
                    "\n=== Dispositivos de ENTRADA / Microfonos ({}) ===",
                    mics.len()
                );
                for (i, m) in mics.iter().enumerate() {
                    let tag = if m.is_default { " [default]" } else { "" };
                    println!("  {i}: {}{tag}\n     {}", m.name, m.id);
                }
            }
            Err(err) => println!("\nNo se pudieron listar microfonos: {err}"),
        }
        return Ok(());
    }
    if let Some(pos) = args.iter().position(|a| a == "--tone") {
        let idx: usize = args
            .get(pos + 1)
            .ok_or("falta el indice del dispositivo")?
            .parse()?;
        let outputs = wasapi::list_render_devices()?;
        let dev = outputs.get(idx).ok_or("indice fuera de rango")?;
        println!("Reproduciendo tono en: {}", dev.name);
        wasapi::play_test_tone(&dev.id)?;
        return Ok(());
    }
    if let Some(pos) = args.iter().position(|a| a == "--calibrate") {
        let idx_a: usize = args.get(pos + 1).ok_or("falta indice A")?.parse()?;
        let idx_b: usize = args.get(pos + 2).ok_or("falta indice B")?.parse()?;
        let outputs = wasapi::list_render_devices()?;
        let dev_a = outputs.get(idx_a).ok_or("indice A fuera de rango")?;
        let dev_b = outputs.get(idx_b).ok_or("indice B fuera de rango")?;
        let mic_id = args
            .iter()
            .position(|a| a == "--mic")
            .and_then(|p| args.get(p + 1))
            .and_then(|s| s.parse::<usize>().ok())
            .and_then(|i| {
                wasapi::list_capture_devices()
                    .ok()?
                    .get(i)
                    .map(|m| m.id.clone())
            });

        println!("Calibrando A='{}' vs B='{}'...", dev_a.name, dev_b.name);
        let report = calibration::calibrate_two_devices(&dev_a.id, &dev_b.id, mic_id.as_deref())
            .map_err(|e| format!("calibracion fallida: {e:?}"))?;
        println!(
            "A: {:.2} ms (SNR {:.1}) | B: {:.2} ms (SNR {:.1})\n\
             Delta: {:.2} ms -> offset recomendado A={:.2} ms, B={:.2} ms",
            report.pair.device_a_ms,
            report.snr_a,
            report.pair.device_b_ms,
            report.snr_b,
            report.pair.delta_ms,
            report.pair.recommended_offset_a_ms,
            report.pair.recommended_offset_b_ms
        );
        return Ok(());
    }
    if args.iter().any(|a| a == "--run") {
        let mut cfg = config::load("sync-audio.ini").unwrap_or_default();
        if let Some(pos) = args.iter().position(|a| a == "--mode") {
            if let Some(m) = args.get(pos + 1) {
                cfg.mode = RoutingMode::from_config_str(m);
            }
        }
        let seconds: u64 = args
            .iter()
            .position(|a| a == "--seconds")
            .and_then(|p| args.get(p + 1))
            .and_then(|s| s.parse().ok())
            .unwrap_or(10);
        let mut engine = AudioEngine::start(cfg)?;
        let deadline = Instant::now() + Duration::from_secs(seconds);
        while Instant::now() < deadline {
            std::thread::sleep(Duration::from_secs(1));
            let telem = engine.telemetry();
            println!(
                "capturing={} mode={} targets={}",
                telem.capturing,
                telem.mode.as_str(),
                telem.targets.len()
            );
            for t in &telem.targets {
                println!(
                    "  {} lat={:.1}ms err={:+.2}ms drift={:+.1}ppm hw={:+.1}ppm resync={} ur={} ram_lock={}",
                    t.format,
                    t.stats.latency_ms,
                    t.stats.error_ms,
                    t.stats.drift_ppm,
                    t.stats.hw_drift_ppm,
                    t.stats.resyncs,
                    t.stats.underruns,
                    t.stats.ram_locked
                );
            }
        }
        engine.stop();
        return Ok(());
    }

    print_help();
    Ok(())
}

fn main() {
    #[cfg(windows)]
    if let Err(err) = run_cli() {
        eprintln!("Error: {err}");
        std::process::exit(1);
    }
    #[cfg(not(windows))]
    {
        println!("sync-audio-rattle requiere Windows WASAPI para ejecucion de audio.");
    }
}
