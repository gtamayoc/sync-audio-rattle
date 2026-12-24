# Support & Troubleshooting

Welcome! Here is where to go depending on what you need:

| Need | Where to Go |
| --- | --- |
| Questions, audio setup help, VB-Cable tips, hardware compatibility | [GitHub Discussions](https://github.com/gtamayoc/sync-audio-rattle/discussions) |
| Reproducible bugs or crashes | [Bug Report Issue Form](https://github.com/gtamayoc/sync-audio-rattle/issues/new?template=01-bug-report.yml) |
| Feature requests or improvements | [Feature Request Issue Form](https://github.com/gtamayoc/sync-audio-rattle/issues/new?template=02-feature-request.yml) |
| Security vulnerabilities | [Private Security Advisory](https://github.com/gtamayoc/sync-audio-rattle/security/advisories/new) (see [`SECURITY.md`](SECURITY.md)) |

---

## Quick Troubleshooting

### Windows Defender SmartScreen warning
Prebuilt release executables are not signed with a commercial Authenticode certificate. Verify the SHA-256 hash against `SHA256SUMS.txt` (or run `gh attestation verify`) as described in [`SECURITY.md`](SECURITY.md).

### No audio or high latency on one device
- Make sure both headphones/speakers are connected and active in Windows Sound Settings.
- Click **Actualizar** in the GUI or verify device indices with `sync-audio-rattle --list`.
- Avoid Bluetooth hands-free (HFP) profile; use stereo A2DP or wired USB/3.5 mm when possible.

### Acoustic auto-calibration fails
- Confirm Windows **Settings → Privacy & security → Microphone** allows desktop apps to access the microphone.
- Temporarily lower background noise and place the microphone equidistant from both audio outputs.
- Specify the microphone explicitly with `--calibrate <a> <b> --mic <idx>`.

### Experimental Dual-Out (VB-Cable) mode
- Open **Ajustes → Habilitar modo Dual-Out (experimental)** in the GUI.
- Set `CABLE Input (VB-Audio Virtual Cable)` as the Windows default playback device.
- Keep `CABLE Input` and your physical devices at the same sample rate (e.g. `48000 Hz`) in Windows Sound Control Panel when possible.

### Configuration file not saving
`sync-audio-rattle` writes `sync-audio.ini` relative to the current working directory. Run it from a writable user folder (e.g. `%LOCALAPPDATA%\SyncAudioRattle` or your own folder), not inside `C:\Program Files`.
