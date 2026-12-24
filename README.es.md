[English](README.md) | **Español**

<p align="center">
  <img src="docs/assets/social-preview.jpg" alt="SyncAudio Rattle — Sincronizador de audio dual sin deriva para Windows" width="100%" />
</p>

<h1 align="center">SyncAudio Rattle</h1>

**Sincronizador y divisor de audio de baja latencia para dos dispositivos en Windows 10/11 (WASAPI).** Reproduce el audio del sistema simultáneamente en dos audífonos o altavoces distintos (por ejemplo, **USB** y **jack 3.5 mm**) con **deriva cero** —incluso bajo alta presión de RAM y CPU—, escrito en Rust con PLL de reloj de hardware, buffers bloqueados en RAM, auto-calibración acústica opcional por micrófono y una especificación formal complementaria en **Rattle / AnTT**.

[![CI](https://github.com/gtamayoc/sync-audio-rattle/actions/workflows/ci.yml/badge.svg)](https://github.com/gtamayoc/sync-audio-rattle/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/gtamayoc/sync-audio-rattle)](https://github.com/gtamayoc/sync-audio-rattle/releases)
[![License: MIT](https://img.shields.io/github/license/gtamayoc/sync-audio-rattle)](LICENSE)
[![Platform](https://img.shields.io/badge/platform-Windows%2010%2F11%20(WASAPI)-0078D6)](#inicio-rápido)
[![Rust](https://img.shields.io/badge/rust-2021%20edition-DEA584)](#compilar-desde-código-fuente)
[![Formal Spec](https://img.shields.io/badge/formal%20spec-Rattle%20%2F%20AnTT-6E56CF)](rattle-spec/README.md)

---

## Capturas de pantalla

La interfaz nativa Win32 (y la CLI) está en **español** y no abre ventana de consola adicional al ejecutarse directamente.

### Modo Loopback compacto (Predeterminado — sin instalar drivers)
![Interfaz principal de SyncAudio Rattle en modo Loopback](docs/assets/gui-main-loopback.png)

### Modo Dual-Out experimental (VB-Cable — activar desde `Ajustes`)
![Interfaz de SyncAudio Rattle con controles Dual-Out experimentales visibles](docs/assets/gui-dual-out.png)

---

## ¿Por qué no se desfasa cuando sube la RAM?

1. **Hilo de audio real-time aislado:** corre bajo **MMCSS `Pro Audio`** + `THREAD_PRIORITY_TIME_CRITICAL`, separado del hilo de control que abre, cierra y reconecta dispositivos WASAPI.
2. **Cero asignaciones en el loop de audio:** los buffers de captura, mapeo de canales, crossfade y salida se pre-asignan al iniciar. La liberación COM/dispositivos se delega al hilo de control.
3. **Páginas bloqueadas en RAM (`VirtualLock`):** reduce fallos de página del buffer circular cuando Windows presiona la memoria física (degrada con seguridad si la cuota de Windows no lo permite).
4. **PLL con reloj de hardware (`IAudioClock` + QPC):** mide la deriva real de cada DAC y la compensa con un **resampler Kaiser-windowed sinc** (`±5000 ppm` / `±0.5%`, inaudible).
5. **Auto-resincronización instantánea con crossfade (3 ms):** si un pico de RAM congela un hilo y el error supera el umbral (o se acumula cola), salta al objetivo exacto sin clics y **conserva la deriva ya aprendida**.
6. **Recuperación rápida de margen:** tras un *underrun* puntual, el margen sube `+3 ms` y vuelve a reducirse tras **20 segundos** limpios (en lugar de esperar 10 minutos).
7. **Auto-calibración acústica opcional (Micrófono):** emite un chirp exponencial (250 Hz → 4 kHz), estima el retardo por correlación cruzada con interpolación parabólica sub-muestra y aplica automáticamente los `offset_ms` recomendados.
8. **100% offline y privado:** cero conexiones de red, cero telemetría y ejecutable nativo ligero.

---

## Inicio rápido

1. **Descarga** el binario de Windows más reciente (`sync-audio-rattle-vX.Y.Z-windows-x86_64.zip` o `.exe`) desde [GitHub Releases](https://github.com/gtamayoc/sync-audio-rattle/releases).
2. **Ejecuta** `sync-audio-rattle.exe` desde una carpeta con permisos de escritura (donde guardará `sync-audio.ini`).
3. **Marca** tus dos salidas (por ejemplo, audífonos USB y jack 3.5 mm), opcionalmente pulsa **Auto-Calibrar (Mic)** y haz clic en **Iniciar**.

### Compilar desde código fuente

```powershell
git clone https://github.com/gtamayoc/sync-audio-rattle.git
cd sync-audio-rattle
cargo build --release --locked
.\target\release\sync-audio-rattle.exe
```

También puedes hacer doble clic en `build-and-run.bat` para compilar en modo release y abrir la interfaz gráfica.

---

## Modos de enrutamiento

| Modo | Software extra | Desfase relativo | Ideal para |
| --- | --- | --- | --- |
| **Loopback (predeterminado)** | Ninguno | Compensado con `offset_ms` | Reflejar al instante la salida predeterminada de Windows |
| **Dual-Out (experimental)** | [VB-Cable](https://vb-audio.com/Cable/) (o similar) | Hasta **0.0 ms** relativos reales | Enviar el mismo stream en paralelo a ambos dispositivos físicos |

> Para mostrar los controles de Dual-Out en la GUI, abre **Ajustes → Habilitar modo Dual-Out (experimental)**.

---

## Arquitectura

```mermaid
flowchart LR
    Src["Salida predeterminada / Cable virtual"] --> Cap["Captura WASAPI Loopback"]
    Cap --> RT["Hilo de Audio Real-Time (MMCSS Pro Audio)"]
    Ctrl["Hilo de Control (Hot-Plug y Drop)"] -.->|"Swap / Config lock-free"| RT
    subgraph RT["Hilo de Audio Real-Time (Cero asignaciones)"]
        PLL["ClockTracker + PLL doble fase"]
        FIFO["ResamplingFifo en RAM fija (Kaiser Sinc)"]
        XF["Crossfade coseno 3 ms + Watchdog A/B"]
        PLL --> FIFO --> XF
    end
    XF --> DevA["Salida A (Audífonos USB)"]
    XF --> DevB["Salida B (Jack 3.5 mm / Altavoces)"]
```

---

## Referencia CLI y auto-calibración

El mismo ejecutable funciona como CLI (se adjunta a la consola padre cuando recibe argumentos):

```powershell
# Abrir la interfaz gráfica explícitamente
.\sync-audio-rattle.exe --gui

# Listar salidas y micrófonos detectados
.\sync-audio-rattle.exe --list

# Probar un tono corto en el dispositivo 1
.\sync-audio-rattle.exe --tone 1

# Ejecutar en consola durante 30 segundos y mostrar telemetría
.\sync-audio-rattle.exe --run --mode loopback --seconds 30

# Auto-calibrar acústicamente dispositivos 0 y 4 con el micrófono 0
.\sync-audio-rattle.exe --calibrate 0 4 --mic 0

# Mostrar versión y ayuda
.\sync-audio-rattle.exe --version
.\sync-audio-rattle.exe --help
```

---

## Especificación formal (`rattle-spec/`)

Los invariantes matemáticos del núcleo de sincronización (`MAX_ADJUST_PPM`, `clamp_ppm`, `ring_slot`, `pll_step_ppm`, `needs_instant_resync`, `clamp_packet_us` e `inter_device_skew_exceeded`) están especificados formalmente en **Rattle** y **AnTT** dentro de [`rattle-spec/`](rattle-spec/README.md) y replicados 1:1 en [`src/sync_core.rs`](src/sync_core.rs).

---

## Seguridad, privacidad y verificación de releases

- **100% offline:** no abre sockets, no envía telemetría ni guarda audio capturado en disco.
- **Aviso de firma (SmartScreen):** al ser un proyecto open-source independiente sin certificado Authenticode comercial, Windows Defender SmartScreen puede mostrar "Editor desconocido". Verifica cada descarga:

```powershell
# Verificar hash SHA-256 contra SHA256SUMS.txt
Get-FileHash .\sync-audio-rattle-windows-x86_64.exe -Algorithm SHA256
Get-Content .\SHA256SUMS.txt

# Verificar attestation de compilación de GitHub
gh attestation verify .\sync-audio-rattle-windows-x86_64.exe --repo gtamayoc/sync-audio-rattle
```

Consulta [`SECURITY.md`](SECURITY.md) para el canal privado de reporte de vulnerabilidades y los límites de memoria segura (`unsafe`).

---

<details>
<summary><strong>Configuración (<code>sync-audio.ini</code>)</strong></summary>

`sync-audio-rattle` lee y escribe `sync-audio.ini` relativo al directorio actual. Guarda el modo de enrutamiento, los IDs opcionales de cable virtual y micrófono, `resync_threshold_ms`, `base_margin_ms`, y por dispositivo `offset_ms`, `gain` e `invert_phase`. Está incluido en `.gitignore` porque contiene GUIDs reales de dispositivos locales.

</details>

<details>
<summary><strong>Solución de problemas y preguntas frecuentes</strong></summary>

- **Falla la calibración con micrófono:** habilita el permiso de micrófono para apps de escritorio en **Configuración → Privacidad y seguridad → Micrófono**, reduce ruido ambiental y usa `--mic <idx>` si es necesario.
- **Latencia o audio mono en Bluetooth:** prefiere USB / jack 3.5 mm o A2DP estéreo en lugar del perfil Hands-Free (HFP).
- **No se guarda la configuración:** ejecuta `sync-audio-rattle.exe` desde una carpeta con permisos de escritura, no dentro de `C:\Program Files`.
- Más ayuda en [`SUPPORT.md`](SUPPORT.md) y [GitHub Discussions](https://github.com/gtamayoc/sync-audio-rattle/discussions).

</details>

<details>
<summary><strong>Gitflow y releases solo por tag</strong></summary>

Este repositorio usa **Gitflow** (`main` + `develop` + `feature/*` / `fix/*` / `release/*` / `hotfix/*`). Hacer commits **nunca** publica una release; `.github/workflows/release.yml` se dispara **únicamente** al empujar un tag SemVer (`vX.Y.Z`) que coincida con `Cargo.toml`. Consulta [`CONTRIBUTING.md`](CONTRIBUTING.md) para los pasos exactos.

</details>

---

## Comunidad y licencia

- [Cómo contribuir (`CONTRIBUTING.md`)](CONTRIBUTING.md)
- [Política de seguridad (`SECURITY.md`)](SECURITY.md)
- [Soporte y solución de problemas (`SUPPORT.md`)](SUPPORT.md)
- [Registro de cambios (`CHANGELOG.md`)](CHANGELOG.md)
- [Código de conducta (`CODE_OF_CONDUCT.md`)](CODE_OF_CONDUCT.md)
- Distribuido bajo la [Licencia MIT](LICENSE).
