# Especificación Formal en Rattle (`rattle-spec/`)

Esta carpeta contiene el núcleo matemático de sincronización escrito en **Rattle**
(`anthropics/rattle`), el lenguaje experimental de verificación formal de Anthropic,
junto con sus especificaciones en **AnTT** (`specs/SyncSpecs.antt`).

## ¿Por qué Rattle está separado del binario de Windows?

El *research preview* oficial de Rattle tiene limitaciones estrictas de plataforma:

- Solo compila ejecutables **ELF para Linux x86-64 (AVX2)**.
- No emite binarios Windows PE/COFF (`.exe` / `.dll`) y no tiene bindings a Win32/WASAPI.
- No está mantenido y su compilación inicial (`./bootstrap.sh`) requiere ~32 GiB de RAM,
  10–100 GB de disco y **4–6 horas** para completar el auto-hosting verificado.

Por eso:

1. **`rattle-spec/src/sync_kernel.rt`** formaliza las propiedades críticas del controlador
   de sincronización con contratos `#[total]`, `requires` y `ensures`:
   - `clamp_ppm`: garantiza ajuste siempre dentro de `[-5000, 5000]` ppm (`±0.5%`).
   - `ring_slot`: garantiza acceso en rango `[0, cap_mask]` sin desbordamiento.
   - `pll_step_ppm`: controlador PI/PLL entero determinista y acotado.
   - `needs_instant_resync`: decisión exacta de resincronización instantánea.
2. **`../src/sync_core.rs`** replica exactamente esos invariantes y constantes en Rust
   nativo para el motor WASAPI de Windows, con pruebas unitarias y de simulación.

## Cómo verificar en WSL2 (opcional)

Desde Ubuntu en WSL2:

```bash
chmod +x verify-wsl.sh
./verify-wsl.sh
```
