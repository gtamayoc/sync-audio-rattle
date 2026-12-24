# MEMORY.md — Memoria persistente de `sync-audio-rattle`

Este archivo conserva decisiones arquitectónicas ("por qué"), restricciones del entorno y hallazgos empíricos verificados entre sesiones de trabajo.

## Rol de este archivo

- **Guardar aquí (`MEMORY.md`):** decisiones técnicas y sus motivos, contexto persistente entre sesiones, resultados medidos en hardware real y deuda técnica conocida.
- **No guardar aquí:**
  - Comandos no obvios, reglas estrictas o *landmines* operativos → van en [`AGENTS.md`](AGENTS.md).
  - Backlog activo o matriz de asignación de tareas → van en [`TASKS.md`](TASKS.md).
  - Guías de uso para el usuario final → van en [`README.md`](README.md) y [`rattle-spec/README.md`](rattle-spec/README.md).
  - GUIDs reales de dispositivos o configuración local → permanecen únicamente en `sync-audio.ini` (ignorado por Git).

## Propósito y límites del proyecto

- Sincronizador de audio de baja latencia para **Windows 10/11 (WASAPI)** diseñado para mantener alineados dos dispositivos distintos (p. ej. audífonos **USB** y **USB + jack 3.5 mm**), incluso bajo presión de RAM o paginación.
- Repositorio activo independiente (`sync-audio-rattle/`).
- `rattle-spec/` contiene la especificación formal complementaria en Rattle/AnTT y se verifica de forma opcional en WSL2 (no forma parte del build nativo de Windows).

## Decisiones técnicas clave (ADRs)

1. **Separación de `rattle-spec/` del binario Windows con paridad manual 1:1**
   - *Por qué:* el *research preview* de Rattle solo compila ELF Linux x86-64 (AVX2), no genera ejecutables Windows ni tiene bindings Win32/WASAPI, y su bootstrap inicial requiere ~32 GiB de RAM y varias horas.
   - *Consecuencia:* `src/sync_core.rs` espeja manualmente las constantes y predicados de `rattle-spec/src/sync_kernel.rt` y `rattle-spec/specs/SyncSpecs.antt` (`MAX_ADJUST_PPM`, `clamp_ppm`, `ring_slot`, `needs_instant_resync`, `clamp_packet_us`, `inter_device_skew_exceeded`).

2. **Motor desacoplado en dos hilos (`control_main` + `audio_main`)**
   - *Por qué:* abrir/reabrir streams WASAPI o manejar *hot-plug* puede bloquear; aislar el loop real-time bajo MMCSS `Pro Audio` + `THREAD_PRIORITY_TIME_CRITICAL` evita cortes y desincronización.
   - *Consecuencia:* el hilo de audio no realiza asignaciones en el loop estable y nunca ejecuta `Drop` de `LoopbackSource` ni `ActiveTarget`; los envía a `dead_sources`/`dead_targets` para que `control_main` los libere.

3. **Buffers pre-asignados con `VirtualLock` y degradación segura**
   - *Por qué:* fijar las páginas del buffer circular en RAM física (`src/rt_mem.rs`) reduce fallos de página cuando Windows presiona la memoria. Si la cuota del sistema lo impide, continúa operando sin bloquearse.
   - *Consecuencia:* un buffer bloqueado con `lock_slice_in_ram` no debe redimensionarse ni realocarse (`VirtualUnlock` usa el puntero y longitud originales).

4. **Resincronización instantánea con crossfade (3 ms) y deriva persistente**
   - *Por qué:* ante un congelamiento del sistema por RAM, esperar a que un PLL lento recupere >8 ms produce desfase prolongado. El salto instantáneo con crossfade evita clics y preserva la deriva de cristal aprendida (`ClockTracker` / `SyncController`).
   - *Consecuencia:* tras un *underrun* puntual, el margen sube `+3 ms` y vuelve a bajar tras **20 segundos** limpios (frente a los ~10 minutos de repetidores típicos).

5. **Dos topologías de enrutamiento (`Loopback` y `DualOutVirtual`)**
   - *Por qué:* `Loopback` funciona sin software adicional reflejando la salida predeterminada; `DualOutVirtual` captura un cable virtual (como VB-Cable) y alimenta ambos dispositivos en paralelo para lograr `0.0 ms` relativos reales.

6. **GUI nativa Win32 en español y configuración local en `sync-audio.ini`**
   - *Por qué:* minimiza dependencias (`windows` 0.101) y evita empaquetar runtimes gráficos pesados; el idioma de UI/CLI es español.
   - *Consecuencia:* `sync-audio.ini` se lee/escribe relativo al directorio actual y permanece en `.gitignore` para proteger los GUIDs de hardware del usuario.

## Línea base verificada

- **Versión actual:** `v1.0.1` (flujo Gitflow con ramas `main` y `develop`, protegidas por Repository Rulesets en GitHub).
- **CI/CD:** `.github/workflows/ci.yml` (build/test/clippy/fmt en Windows, pruebas de núcleo en Linux y auditoría `rustsec/audit-check`) y `.github/workflows/release.yml` (publicación automática exclusivamente por tag semántico `v*.*.*`).
- **Verificación offline (no cubre rutas live `#[cfg(windows)]` WASAPI/Win32):**
  - `cargo fmt --all -- --check`
  - `cargo test`
  - `cargo clippy --all-targets -- -D warnings`
- **Verificación manual en Windows:** `--list`, `--tone <idx>`, `--run`, `--calibrate <a> <b>`, `--version`, `--gui`.

## Registro de hallazgos empíricos y hardware

Anotar aquí resultados medidos reales (latencia, *underruns*, `resyncs`, `hw_drift_ppm`, comportamiento bajo presión de RAM) **sin incluir GUIDs privados**.

| Fecha | Escenario / Dispositivos | Observación medida | Acción / Estado |
| --- | --- | --- | --- |
| _pendiente_ | _p. ej. USB + USB/Jack bajo carga de RAM_ | _registrar valores de `--run` o GUI_ | _abierto / resuelto_ |

## Mantenimiento

- Añadir una entrada nueva cuando se tome una decisión arquitectónica relevante o se verifique un comportamiento real en Windows/WASAPI.
- Actualizar o eliminar entradas que queden obsoletas tras cambios de diseño o código.
- Nunca copiar secretos, credenciales ni el contenido de `sync-audio.ini`.
