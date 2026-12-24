# TASKS.md — Asignación de tareas y tablero de `sync-audio-rattle`

Usa este archivo para decidir rápidamente qué archivos tocar según la tarea y para llevar el seguimiento del backlog activo.

## 1. Distribución de archivos de gobierno y documentación

| Archivo | Qué guardar aquí | Qué NO guardar aquí |
| --- | --- | --- |
| [`.gitignore`](.gitignore) | Patrones de compilación, temporales, IDEs y configuración local privada. | Código, notas de diseño o tareas. |
| [`.gitattributes`](.gitattributes) | Normalización de finales de línea (`LF` para Rust/WSL2/Rattle/Markdown, `CRLF` para scripts Windows). | Reglas de negocio o configuración de entorno. |
| [`AGENTS.md`](AGENTS.md) | Solo comandos no obvios, *landmines* e invariantes estrictos para agentes. | Resúmenes de arquitectura, listas de tareas o logs de sesión. |
| [`MEMORY.md`](MEMORY.md) | Decisiones arquitectónicas ("por qué"), contexto entre sesiones y mediciones reales. | Backlog activo o GUIDs privados de `sync-audio.ini`. |
| [`TASKS.md`](TASKS.md) | Matriz de enrutamiento tarea → archivo, plantilla de asignación y tablero de tareas. | Detalles extensos de implementación o secretos locales. |
| [`README.md`](README.md) | Documentación orientada al usuario final (características, modos y uso rápido). | Notas internas de depuración o backlog. |
| [`rattle-spec/README.md`](rattle-spec/README.md) | Explicación y guía WSL2 de la especificación formal Rattle/AnTT. | Instrucciones del build rutinario de Windows. |
| `sync-audio.ini` *(gitignored)* | Configuración y GUIDs reales de dispositivos en la máquina local. | Nada que deba versionarse ni sobrescribirse en pruebas. |
| `.github/` | Workflows CI/CD (`ci.yml`, `release.yml`), Dependabot, `CODEOWNERS` y plantillas YAML de Issues/PR. | Secretos o lógica de audio. |
| `docs/assets/` | Capturas reales de la GUI y banner `social-preview.png` para README y GitHub. | Capturas con GUIDs privados. |

## 2. Matriz de asignación de tareas → archivos de código

| Tipo de tarea / Dominio | Archivo(s) principal(es) | Archivos acoplados / espejo | Verificación mínima |
| --- | --- | --- | --- |
| Interfaz Win32, controles, layout y textos UI | [`src/gui.rs`](src/gui.rs) | [`src/config.rs`](src/config.rs) si agrega campos persistidos | `cargo clippy --all-targets -- -D warnings` + prueba manual `--gui` (textos en español) |
| CLI, flags, argumentos y ayuda de consola | [`src/main.rs`](src/main.rs) | [`src/config.rs`](src/config.rs) si lee/expone opciones | `cargo clippy --all-targets -- -D warnings` + prueba manual `--help`/`--list`/`--run` (textos en español) |
| Persistencia INI, validaciones y nuevos parámetros | [`src/config.rs`](src/config.rs) | [`src/gui.rs`](src/gui.rs) / [`src/main.rs`](src/main.rs) si se exponen | `cargo test` (usar `std::env::temp_dir()`, no tocar `sync-audio.ini`) |
| Calibración acústica, chirp y correlación cruzada | [`src/calibration.rs`](src/calibration.rs) | [`src/wasapi.rs`](src/wasapi.rs) si cambia la captura de micrófono | `cargo test` + prueba manual `--calibrate <a> <b>` |
| Conversión PCM/Float y matriz de canales | [`src/dsp.rs`](src/dsp.rs) | [`src/sync_core.rs`](src/sync_core.rs) si cambia la firma usada por el pipeline | `cargo test` |
| Motor de 2 hilos, ciclo de vida, *hot-plug* y telemetría | [`src/engine.rs`](src/engine.rs) | [`src/sync_core.rs`](src/sync_core.rs) / [`src/wasapi.rs`](src/wasapi.rs) según interfaz | `cargo test` + prueba manual `--run` (sin asignaciones ni drops en `audio_main`) |
| Backend WASAPI, MMCSS, `IAudioClock`, keep-alive y micrófono | [`src/wasapi.rs`](src/wasapi.rs) | [`src/engine.rs`](src/engine.rs) / [`src/calibration.rs`](src/calibration.rs) si cambia el API interno | `cargo clippy --all-targets -- -D warnings` + prueba manual `--list`/`--tone`/`--run` |
| Bloqueo de memoria (`VirtualLock`) y reloj QPC | [`src/rt_mem.rs`](src/rt_mem.rs) | [`src/sync_core.rs`](src/sync_core.rs) (nunca redimensionar buffers fijados) | `cargo test` |
| Núcleo de sincronización, PLL, `ClockTracker`, `ResamplingFifo`, `OutputPipeline` y crossfade | [`src/sync_core.rs`](src/sync_core.rs) | **Obligatorio** espejar en [`rattle-spec/src/sync_kernel.rt`](rattle-spec/src/sync_kernel.rt) y [`rattle-spec/specs/SyncSpecs.antt`](rattle-spec/specs/SyncSpecs.antt) si cambian `MAX_ADJUST_PPM`, `clamp_ppm`, `ring_slot`, `needs_instant_resync`, `clamp_packet_us` o `inter_device_skew_exceeded` | `cargo test` + `cargo clippy --all-targets -- -D warnings` |
| Especificación formal Rattle/AnTT | [`rattle-spec/src/sync_kernel.rt`](rattle-spec/src/sync_kernel.rt), [`rattle-spec/specs/SyncSpecs.antt`](rattle-spec/specs/SyncSpecs.antt), [`rattle-spec/BUILD.bazel`](rattle-spec/BUILD.bazel) | [`src/sync_core.rs`](src/sync_core.rs) en espejo 1:1 | Revisión manual de paridad (NO ejecutar `verify-wsl.sh` en tareas rutinarias) |

## 3. Plantilla estándar para asignar una nueva tarea

```markdown
- **Objetivo:** <qué debe lograr o corregir>
- **Archivos objetivo:** `<ruta/archivo>` (y espejo si aplica)
- **No tocar:** `sync-audio.ini` y módulos fuera de alcance
- **Verificación:** `cargo test` + `cargo clippy --all-targets -- -D warnings` [+ prueba manual `--...`]
```

## 4. Tablero de tareas

### En curso
- *(ninguna)*

### Pendientes
- *(añadir aquí la siguiente tarea usando la plantilla anterior)*

### Bloqueadas
- *(ninguna)*

### Completadas
- Preparar archivos base de gobierno y enrutamiento (`.gitignore`, `.gitattributes`, `AGENTS.md`, `MEMORY.md`, `TASKS.md`).
