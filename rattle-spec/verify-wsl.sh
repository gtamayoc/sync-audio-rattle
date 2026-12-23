#!/usr/bin/env bash
# verify-wsl.sh - Guia automatizada para verificar rattle-spec/ en WSL2 (Ubuntu x86-64 AVX2).
#
# IMPORTANTE:
#   Rattle (anthropics/rattle) es un research preview solo para Linux x86-64 con AVX2.
#   Su primer ./bootstrap.sh requiere ~32 GiB RAM, ~10-100 GB de disco y varias horas.
#   Este script NO se ejecuta automaticamente durante el build de Windows.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
RATTLE_DIR="${RATTLE_DIR:-$HOME/rattle}"

if [[ "$(uname -m)" != "x86_64" ]]; then
  echo "ERROR: Rattle requiere arquitectura x86_64."
  exit 1
fi

if ! grep -q avx2 /proc/cpuinfo; then
  echo "ERROR: Rattle requiere soporte de instrucciones AVX2."
  exit 1
fi

if [[ ! -d "$RATTLE_DIR" ]]; then
  echo "Clonando anthropics/rattle en $RATTLE_DIR..."
  git clone https://github.com/anthropics/rattle.git "$RATTLE_DIR"
fi

if [[ ! -x "$RATTLE_DIR/rattle/bazel-bin/rattle" ]]; then
  echo "Preparando toolchain de AnTT y ejecutando bootstrap (puede tardar varias horas)..."
  (cd "$RATTLE_DIR/antt" && rustup target add x86_64-unknown-linux-musl)
  (cd "$RATTLE_DIR/rattle" && ./bootstrap.sh)
fi

DEST="$RATTLE_DIR/rattle/examples/sync_kernel"
mkdir -p "$DEST"
cp -r "$SCRIPT_DIR"/* "$DEST"/

echo "Verificando contratos formales en Rattle + AnTT..."
(cd "$RATTLE_DIR/rattle" && bazel build //examples/sync_kernel:sync_kernel)
echo "OK: contratos verificados."
