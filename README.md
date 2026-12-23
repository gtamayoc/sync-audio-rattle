# SyncAudio Rattle

Sincronizador de audio de baja latencia desde cero para **Windows 10/11 (WASAPI)** pensado para mantener alineados dos dispositivos distintos (por ejemplo, unos audífonos **solo USB** y otros **USB + jack 3.5 mm**), incluso cuando el PC consume mucha RAM o sufre picos de paginación.

Incluye además la carpeta [`rattle-spec/`](rattle-spec/README.md) con el núcleo matemático de sincronización especificado formalmente en **Rattle** (el lenguaje experimental de Anthropic) y **AnTT**, listo para verificarse en WSL2.

---

## ¿Por qué no se desfasa cuando sube la RAM?

1. **Hilo de audio real-time aislado:** corre bajo **MMCSS `Pro Audio`** + `THREAD_PRIORITY_TIME_CRITICAL`, separado del hilo de control que abre/reabre dispositivos.
2. **Cero asignaciones en el loop de audio:** todos los buffers de captura, mapeo de canales, crossfade y salida se pre-asignan al iniciar.
3. **Páginas bloqueadas en RAM (`VirtualLock`):** reduce fallos de página del buffer circular cuando Windows presiona la memoria física (degrada con seguridad si la cuota de Windows no lo permite).
4. **PLL con reloj de hardware (`IAudioClock` + QPC):** mide la deriva real de cada DAC y la compensa con un resampler Kaiser-windowed sinc (`±5000 ppm` máximo, inaudible).
5. **Auto-resincronización instantánea con crossfade (3 ms):** si un pico de RAM congela un hilo y el error supera **8 ms** (o se acumulan >40 ms de cola), salta al objetivo exacto con crossfade sin clics y **conserva la deriva ya aprendida**.
6. **Recuperación rápida de margen:** si hay un *underrun* puntual, el margen sube `+3 ms` y vuelve a reducirse tras **20 segundos** limpios (en lugar de esperar 10 minutos como en `upstream`).

---

## Modos de enrutamiento

1. **Loopback directo (sin instalar nada):** captura la salida predeterminada de Windows y la refleja en el segundo dispositivo.
2. **Dual-Out con cable virtual (0.0 ms relativos reales):** captura un dispositivo virtual (como *VB-Cable*) configurado como salida predeterminada de Windows y envía el mismo stream en paralelo a **ambos** dispositivos físicos (USB y USB+Jack), aplicando un offset compensatorio exacto al más rápido.

---

## Auto-calibración acústica opcional (Micrófono)

Desde la GUI pulsa **Auto-Calibrar (Mic)** (o usa `--calibrate <a> <b> [--mic <idx>]`). Emite un chirp exponencial (250 Hz → 4 kHz) en cada salida, estima el retardo por correlación cruzada con interpolación parabólica sub-muestra y asigna automáticamente los `offset_ms` recomendados.

---

## Uso rápido

```powershell
# Compilar en modo release
cargo build --release

# Abrir interfaz gráfica
.\target\release\sync-audio-rattle.exe

# Listar salidas y micrófonos detectados
.\target\release\sync-audio-rattle.exe --list

# Probar un tono corto en el dispositivo 1
.\target\release\sync-audio-rattle.exe --tone 1

# Auto-calibrar acústicamente dispositivos 1 y 2
.\target\release\sync-audio-rattle.exe --calibrate 1 2
```

---

## Especificación formal en Rattle (`rattle-spec/`)

Consulta [`rattle-spec/README.md`](rattle-spec/README.md) para ver cómo `rattle-spec/src/sync_kernel.rt` y `rattle-spec/specs/SyncSpecs.antt` formalizan `clamp_ppm`, `ring_slot`, `pll_step_ppm` y `needs_instant_resync`, y cómo verificarlos opcionalmente en WSL2 con `./verify-wsl.sh`.
