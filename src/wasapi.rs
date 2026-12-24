//! Windows WASAPI backend with event-driven I/O, MMCSS `Pro Audio` scheduling,
//! `IAudioClock` hardware timing, silent keep-alive streams, and microphone helpers.

use crate::dsp::SampleType;

/// Public endpoint metadata returned by device enumeration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioEndpoint {
    pub id: String,
    pub name: String,
    pub is_default: bool,
    pub is_virtual_cable: bool,
}

/// Parsed audio mix format descriptor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParsedFormat {
    pub sample_type: SampleType,
    pub sample_rate: u32,
    pub channels: u16,
    pub block_align: u16,
    pub channel_mask: u32,
}

impl ParsedFormat {
    #[must_use]
    pub fn describe(&self) -> String {
        let kind = match self.sample_type {
            SampleType::Float32 => "32-bit float",
            SampleType::Int16 => "16-bit PCM",
            SampleType::Int24 => "24-bit PCM",
            SampleType::Int32 => "32-bit PCM",
            SampleType::Unsupported => "unsupported",
        };
        format!("{} Hz, {} ch, {}", self.sample_rate, self.channels, kind)
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use crate::dsp::{from_f32, to_f32};
    use crate::rt_mem::qpc_seconds;
    use core::ffi::c_void;
    use core::ptr::addr_of;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};
    use windows::core::{w, GUID, HRESULT, PCWSTR};
    use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
    use windows::Win32::Foundation::{CloseHandle, HANDLE, RPC_E_CHANGED_MODE};
    use windows::Win32::Media::Audio::{
        eCapture, eConsole, eRender, IAudioCaptureClient, IAudioClient, IAudioClock,
        IAudioRenderClient, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator,
        AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
        AUDCLNT_STREAMFLAGS_LOOPBACK, DEVICE_STATE_ACTIVE, WAVEFORMATEX, WAVEFORMATEXTENSIBLE,
    };
    use windows::Win32::Media::Multimedia::WAVE_FORMAT_IEEE_FLOAT;
    use windows::Win32::System::Com::StructuredStorage::PropVariantToString;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
        COINIT_MULTITHREADED, STGM_READ,
    };
    use windows::Win32::System::Threading::{
        AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW, CreateEventW,
        SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL,
    };
    use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;

    const WAVE_FORMAT_PCM_TAG: u16 = 1;
    const WAVE_FORMAT_EXTENSIBLE_TAG: u16 = 0xFFFE;
    // Standard Windows KSDATAFORMAT_SUBTYPE_PCM / KSDATAFORMAT_SUBTYPE_IEEE_FLOAT GUIDs.
    const KSDATAFORMAT_SUBTYPE_PCM: GUID =
        GUID::from_u128(0x0000_0001_0000_0010_8000_00aa_0038_9b71);
    const KSDATAFORMAT_SUBTYPE_IEEE_FLOAT: GUID =
        GUID::from_u128(0x0000_0003_0000_0010_8000_00aa_0038_9b71);
    const CAPTURE_BUFFER_HNS: i64 = 2_000_000; // 200 ms loopback ring
    const SILENCE_BUFFER_HNS: i64 = 1_000_000; // 100 ms keep-alive
    const RENDER_BUFFER_HNS: i64 = 400_000; // 40 ms low-latency target buffer

    /// RAII wrapper for COM initialization.
    /// Treats `RPC_E_CHANGED_MODE` as already initialized (does not uninitialize).
    pub struct ComGuard {
        should_uninit: bool,
    }

    impl ComGuard {
        pub fn init_mta() -> windows::core::Result<Self> {
            // SAFETY: initializes COM on the current thread.
            let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            if hr == RPC_E_CHANGED_MODE {
                Ok(Self {
                    should_uninit: false,
                })
            } else {
                hr.ok()?;
                Ok(Self {
                    should_uninit: true,
                })
            }
        }
    }

    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.should_uninit {
                // SAFETY: matches a successful CoInitializeEx on this thread.
                unsafe { CoUninitialize() };
            }
        }
    }

    /// RAII wrapper for `CoTaskMemFree`-owned `WAVEFORMATEX*`.
    pub struct MixFormatGuard {
        ptr: *mut WAVEFORMATEX,
    }

    impl MixFormatGuard {
        pub fn new(ptr: *mut WAVEFORMATEX) -> windows::core::Result<Self> {
            if ptr.is_null() {
                Err(windows::core::Error::from_thread())
            } else {
                Ok(Self { ptr })
            }
        }

        pub fn as_ptr(&self) -> *const WAVEFORMATEX {
            self.ptr
        }
    }

    impl Drop for MixFormatGuard {
        fn drop(&mut self) {
            if !self.ptr.is_null() {
                // SAFETY: allocated by IAudioClient::GetMixFormat.
                unsafe { CoTaskMemFree(Some(self.ptr.cast::<c_void>())) };
            }
        }
    }

    /// RAII wrapper for a Win32 `HANDLE`.
    pub struct HandleGuard(pub HANDLE);

    impl HandleGuard {
        pub fn create_auto_event() -> windows::core::Result<Self> {
            // SAFETY: creates an unnamed auto-reset event.
            let handle = unsafe { CreateEventW(None, false, false, None)? };
            Ok(Self(handle))
        }

        pub fn raw(&self) -> HANDLE {
            self.0
        }
    }

    impl Drop for HandleGuard {
        fn drop(&mut self) {
            if !self.0.is_invalid() && !self.0 .0.is_null() {
                // SAFETY: handle owned by this guard.
                unsafe {
                    let _ = CloseHandle(self.0);
                }
            }
        }
    }

    /// RAII guard for MMCSS `Pro Audio` real-time thread scheduling.
    pub struct MmcssGuard {
        handle: HANDLE,
    }

    impl MmcssGuard {
        pub fn enter_pro_audio() -> Self {
            let mut task_index = 0_u32;
            // SAFETY: registers the calling thread with MMCSS.
            let handle = unsafe {
                AvSetMmThreadCharacteristicsW(w!("Pro Audio"), &mut task_index).unwrap_or_default()
            };
            unsafe {
                let _ = SetThreadPriority(
                    windows::Win32::System::Threading::GetCurrentThread(),
                    THREAD_PRIORITY_TIME_CRITICAL,
                );
            }
            Self { handle }
        }
    }

    impl Drop for MmcssGuard {
        fn drop(&mut self) {
            if !self.handle.is_invalid() && !self.handle.0.is_null() {
                // SAFETY: matches AvSetMmThreadCharacteristicsW.
                unsafe {
                    let _ = AvRevertMmThreadCharacteristics(self.handle);
                }
            }
        }
    }

    /// Parses `WAVEFORMATEX` / `WAVEFORMATEXTENSIBLE` without unaligned references.
    ///
    /// # Safety
    /// `ptr` must point to a valid `WAVEFORMATEX` (and `WAVEFORMATEXTENSIBLE` if `wFormatTag == WAVE_FORMAT_EXTENSIBLE`).
    pub unsafe fn parse_mix_format(ptr: *const WAVEFORMATEX) -> Option<ParsedFormat> {
        let base = ptr.read_unaligned();
        let channels = base.nChannels;
        let sample_rate = base.nSamplesPerSec;
        let block_align = base.nBlockAlign;
        let bits = base.wBitsPerSample;
        if channels == 0 || sample_rate == 0 || block_align == 0 {
            return None;
        }

        let (sample_type, channel_mask) = if base.wFormatTag == WAVE_FORMAT_EXTENSIBLE_TAG {
            let ext_ptr = ptr.cast::<WAVEFORMATEXTENSIBLE>();
            let sub_format: GUID = addr_of!((*ext_ptr).SubFormat).read_unaligned();
            let mask: u32 = addr_of!((*ext_ptr).dwChannelMask).read_unaligned();
            let st = if sub_format == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT && bits == 32 {
                SampleType::Float32
            } else if sub_format == KSDATAFORMAT_SUBTYPE_PCM {
                match bits {
                    16 => SampleType::Int16,
                    24 => SampleType::Int24,
                    32 => SampleType::Int32,
                    _ => SampleType::Unsupported,
                }
            } else {
                SampleType::Unsupported
            };
            (st, mask)
        } else if base.wFormatTag == WAVE_FORMAT_IEEE_FLOAT as u16 && bits == 32 {
            (SampleType::Float32, 0)
        } else if base.wFormatTag == WAVE_FORMAT_PCM_TAG {
            let st = match bits {
                16 => SampleType::Int16,
                24 => SampleType::Int24,
                32 => SampleType::Int32,
                _ => SampleType::Unsupported,
            };
            (st, 0)
        } else {
            (SampleType::Unsupported, 0)
        };

        if sample_type == SampleType::Unsupported {
            return None;
        }
        Some(ParsedFormat {
            sample_type,
            sample_rate,
            channels,
            block_align,
            channel_mask,
        })
    }

    fn is_virtual_name(name: &str) -> bool {
        let lower = name.to_ascii_lowercase();
        lower.contains("vb-audio")
            || lower.contains("cable")
            || lower.contains("virtual")
            || lower.contains("voicemeeter")
    }

    /// Selects the preferred virtual cable endpoint, preferring standard stereo
    /// `CABLE Input` over multi-channel variants such as `CABLE In 16ch`.
    #[must_use]
    pub fn pick_preferred_virtual_cable(endpoints: &[AudioEndpoint]) -> Option<&AudioEndpoint> {
        endpoints
            .iter()
            .find(|e| e.is_virtual_cable && !e.name.to_ascii_lowercase().contains("16ch"))
            .or_else(|| endpoints.iter().find(|e| e.is_virtual_cable))
    }

    pub fn create_enumerator() -> windows::core::Result<IMMDeviceEnumerator> {
        // SAFETY: standard COM activation.
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
    }

    pub fn default_render_id(enumerator: &IMMDeviceEnumerator) -> windows::core::Result<String> {
        let device = unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole)? };
        Ok(unsafe { device.GetId()?.to_string().unwrap_or_default() })
    }

    pub fn open_device_by_id(
        enumerator: &IMMDeviceEnumerator,
        id: &str,
    ) -> windows::core::Result<IMMDevice> {
        let wide: Vec<u16> = id.encode_utf16().chain(Some(0)).collect();
        unsafe { enumerator.GetDevice(PCWSTR(wide.as_ptr())) }
    }

    fn list_endpoints(
        flow: windows::Win32::Media::Audio::EDataFlow,
    ) -> windows::core::Result<Vec<AudioEndpoint>> {
        let _com = ComGuard::init_mta()?;
        let enumerator = create_enumerator()?;
        let default_id = unsafe { enumerator.GetDefaultAudioEndpoint(flow, eConsole) }
            .ok()
            .and_then(|d| unsafe { d.GetId().ok() })
            .and_then(|pw| unsafe { pw.to_string().ok() })
            .unwrap_or_default();

        let collection = unsafe { enumerator.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE)? };
        let count = unsafe { collection.GetCount()? };
        let mut endpoints = Vec::with_capacity(count as usize);

        for i in 0..count {
            let device = unsafe { collection.Item(i)? };
            let id = unsafe { device.GetId()?.to_string().unwrap_or_default() };
            let store: IPropertyStore = unsafe { device.OpenPropertyStore(STGM_READ)? };
            let value = unsafe { store.GetValue(&PKEY_Device_FriendlyName as *const _)? };
            let mut text = [0_u16; 256];
            let name = if unsafe { PropVariantToString(&value, &mut text) }.is_ok() {
                String::from_utf16_lossy(&text)
                    .trim_end_matches('\0')
                    .to_owned()
            } else {
                "Unknown audio device".to_owned()
            };
            let is_virtual_cable = is_virtual_name(&name);
            endpoints.push(AudioEndpoint {
                is_default: id == default_id,
                is_virtual_cable,
                id,
                name,
            });
        }
        endpoints.sort_by_key(|ep| !ep.is_default);
        Ok(endpoints)
    }

    /// Lists active Windows playback (`eRender`) endpoints.
    pub fn list_render_devices() -> windows::core::Result<Vec<AudioEndpoint>> {
        list_endpoints(eRender)
    }

    /// Lists active Windows recording (`eCapture`) endpoints (microphones).
    pub fn list_capture_devices() -> windows::core::Result<Vec<AudioEndpoint>> {
        list_endpoints(eCapture)
    }

    /// Loopback capture stream with an optional silent keep-alive render stream
    /// so packets keep flowing even during complete silence.
    pub struct LoopbackSource {
        pub id: String,
        pub format: ParsedFormat,
        client: IAudioClient,
        capture: IAudioCaptureClient,
        event: Option<HandleGuard>,
        silent_client: Option<IAudioClient>,
        silent_render: Option<IAudioRenderClient>,
        silent_frames: u32,
        scratch_f32: Vec<f32>,
    }

    impl LoopbackSource {
        pub fn open(
            enumerator: &IMMDeviceEnumerator,
            device_id: &str,
        ) -> windows::core::Result<Self> {
            let device = open_device_by_id(enumerator, device_id)?;
            let mut chosen: Option<(
                IAudioClient,
                ParsedFormat,
                Option<HandleGuard>,
                *mut WAVEFORMATEX,
            )> = None;
            let mut last_err: Option<windows::core::Error> = None;

            for attempt in 0..2 {
                let use_events = attempt == 0;
                let client: IAudioClient = unsafe { device.Activate(CLSCTX_ALL, None)? };
                let mix_ptr = unsafe { client.GetMixFormat()? };
                let mix = MixFormatGuard::new(mix_ptr)?;
                let Some(fmt) = (unsafe { parse_mix_format(mix.as_ptr()) }) else {
                    return Err(windows::core::Error::new(
                        HRESULT(0x8889_0008_u32 as i32), // AUDCLNT_E_UNSUPPORTED_FORMAT
                        "Unsupported loopback audio format",
                    ));
                };
                let flags = AUDCLNT_STREAMFLAGS_LOOPBACK
                    | if use_events {
                        AUDCLNT_STREAMFLAGS_EVENTCALLBACK
                    } else {
                        0
                    };
                let init = unsafe {
                    client.Initialize(
                        AUDCLNT_SHAREMODE_SHARED,
                        flags,
                        CAPTURE_BUFFER_HNS,
                        0,
                        mix.as_ptr(),
                        None,
                    )
                };
                match init {
                    Ok(()) => {
                        if use_events {
                            let ev = HandleGuard::create_auto_event()?;
                            if let Err(err) = unsafe { client.SetEventHandle(ev.raw()) } {
                                last_err = Some(err);
                                continue;
                            }
                            let mix_owned = unsafe { client.GetMixFormat()? };
                            chosen = Some((client, fmt, Some(ev), mix_owned));
                            break;
                        }
                        let mix_owned = unsafe { client.GetMixFormat()? };
                        chosen = Some((client, fmt, None, mix_owned));
                        break;
                    }
                    Err(err) => last_err = Some(err),
                }
            }

            let Some((client, format, event, mix_for_silent)) = chosen else {
                return Err(last_err.unwrap_or_else(|| {
                    windows::core::Error::new(
                        HRESULT(0x8889_0008_u32 as i32),
                        "Loopback stream initialization failed",
                    )
                }));
            };
            let mix_silent_guard = MixFormatGuard::new(mix_for_silent)?;
            let capture: IAudioCaptureClient = unsafe { client.GetService()? };

            // Optional silent keep-alive stream keeps loopback ticking continuously.
            let (silent_client, silent_render, silent_frames) = (|| -> windows::core::Result<_> {
                let sc: IAudioClient = unsafe { device.Activate(CLSCTX_ALL, None)? };
                unsafe {
                    sc.Initialize(
                        AUDCLNT_SHAREMODE_SHARED,
                        0,
                        SILENCE_BUFFER_HNS,
                        0,
                        mix_silent_guard.as_ptr(),
                        None,
                    )?;
                }
                let frames = unsafe { sc.GetBufferSize()? };
                let sr: IAudioRenderClient = unsafe { sc.GetService()? };
                let _buf = unsafe { sr.GetBuffer(frames)? };
                unsafe { sr.ReleaseBuffer(frames, AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)? };
                unsafe { sc.Start()? };
                Ok((Some(sc), Some(sr), frames))
            })()
            .unwrap_or((None, None, 0));

            unsafe { client.Start()? };
            let max_scratch = (format.sample_rate as usize / 2) * format.channels as usize;
            Ok(Self {
                id: device_id.to_owned(),
                format,
                client,
                capture,
                event,
                silent_client,
                silent_render,
                silent_frames,
                scratch_f32: vec![0.0_f32; max_scratch.max(4_096)],
            })
        }

        pub fn event_handle(&self) -> Option<HANDLE> {
            self.event.as_ref().map(HandleGuard::raw)
        }

        /// Reads one available packet into the internal scratch buffer without allocating.
        /// Returns `Ok(Some((frames, is_silent, samples)))`.
        pub fn read_packet(&mut self) -> windows::core::Result<Option<(u32, bool, &[f32])>> {
            let next = unsafe { self.capture.GetNextPacketSize()? };
            if next == 0 {
                return Ok(None);
            }
            let mut data = core::ptr::null_mut();
            let mut frames = 0_u32;
            let mut flags = 0_u32;
            unsafe {
                self.capture
                    .GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
            }
            let silent = (flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0;
            let count = (frames as usize) * (self.format.channels as usize);
            if !silent && count <= self.scratch_f32.len() && !data.is_null() {
                let bytes = (frames as usize) * (self.format.block_align as usize);
                let src = unsafe { core::slice::from_raw_parts(data, bytes) };
                to_f32(
                    self.format.sample_type,
                    src,
                    &mut self.scratch_f32[..count],
                    count,
                );
            }
            unsafe { self.capture.ReleaseBuffer(frames)? };
            let slice_len = count.min(self.scratch_f32.len());
            Ok(Some((frames, silent, &self.scratch_f32[..slice_len])))
        }

        pub fn feed_keepalive_silence(&self) {
            if let (Some(sc), Some(sr)) = (&self.silent_client, &self.silent_render) {
                if let Ok(padding) = unsafe { sc.GetCurrentPadding() } {
                    let space = self.silent_frames.saturating_sub(padding);
                    if space >= self.silent_frames / 2 {
                        if let Ok(_buf) = unsafe { sr.GetBuffer(space) } {
                            unsafe {
                                let _ =
                                    sr.ReleaseBuffer(space, AUDCLNT_BUFFERFLAGS_SILENT.0 as u32);
                            }
                        }
                    }
                }
            }
        }
    }

    impl Drop for LoopbackSource {
        fn drop(&mut self) {
            unsafe {
                let _ = self.client.Stop();
                if let Some(ref sc) = self.silent_client {
                    let _ = sc.Stop();
                }
            }
        }
    }

    /// Event-driven shared-mode WASAPI render target with `IAudioClock` access.
    pub struct RenderTarget {
        pub id: String,
        pub format: ParsedFormat,
        client: IAudioClient,
        render: IAudioRenderClient,
        clock: Option<IAudioClock>,
        clock_freq: f64,
        event: HandleGuard,
        pub buffer_frames: u32,
        pub period_frames: u32,
        pub queue_frames: u32,
    }

    impl RenderTarget {
        pub fn open(
            enumerator: &IMMDeviceEnumerator,
            device_id: &str,
        ) -> windows::core::Result<Self> {
            let device = open_device_by_id(enumerator, device_id)?;
            let client: IAudioClient = unsafe { device.Activate(CLSCTX_ALL, None)? };
            let mix_ptr = unsafe { client.GetMixFormat()? };
            let mix = MixFormatGuard::new(mix_ptr)?;
            let Some(format) = (unsafe { parse_mix_format(mix.as_ptr()) }) else {
                return Err(windows::core::Error::new(
                    HRESULT(0x8889_0008_u32 as i32),
                    "Unsupported render audio format",
                ));
            };

            unsafe {
                client.Initialize(
                    AUDCLNT_SHAREMODE_SHARED,
                    AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
                    RENDER_BUFFER_HNS,
                    0,
                    mix.as_ptr(),
                    None,
                )?;
            }
            let event = HandleGuard::create_auto_event()?;
            unsafe { client.SetEventHandle(event.raw())? };
            let buffer_frames = unsafe { client.GetBufferSize()? };
            let render: IAudioRenderClient = unsafe { client.GetService()? };

            let (clock, clock_freq) = unsafe {
                match client.GetService::<IAudioClock>() {
                    Ok(c) => {
                        let f = c.GetFrequency().unwrap_or(0) as f64;
                        (Some(c), f)
                    }
                    Err(_) => (None, 0.0),
                }
            };

            let mut default_period = 0_i64;
            let period_hns = unsafe {
                if client
                    .GetDevicePeriod(Some(&mut default_period), None)
                    .is_ok()
                    && default_period > 0
                {
                    default_period
                } else {
                    100_000 // 10 ms fallback
                }
            };
            let period_frames =
                ((f64::from(format.sample_rate) * period_hns as f64 / 10_000_000.0) + 0.5) as u32;
            let period_frames = period_frames.max(1);
            let queue_frames = buffer_frames.min(period_frames.saturating_mul(2));

            // Prime the queue with silence before starting.
            let _buf = unsafe { render.GetBuffer(queue_frames)? };
            unsafe { render.ReleaseBuffer(queue_frames, AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)? };
            unsafe { client.Start()? };

            Ok(Self {
                id: device_id.to_owned(),
                format,
                client,
                render,
                clock,
                clock_freq,
                event,
                buffer_frames,
                period_frames,
                queue_frames,
            })
        }

        pub fn event_handle(&self) -> HANDLE {
            self.event.raw()
        }

        /// Reads hardware clock position in seconds paired with monotonic QPC time.
        pub fn clock_sample(&self) -> Option<(f64, f64)> {
            let clock = self.clock.as_ref()?;
            if self.clock_freq <= 0.0 {
                return None;
            }
            let mut pos = 0_u64;
            unsafe { clock.GetPosition(&mut pos, None).ok()? };
            Some((pos as f64 / self.clock_freq, qpc_seconds()))
        }

        pub fn current_padding(&self) -> windows::core::Result<u32> {
            unsafe { self.client.GetCurrentPadding() }
        }

        pub fn write_frames(
            &self,
            frames: u32,
            samples: &[f32],
            audible: bool,
        ) -> windows::core::Result<()> {
            if frames == 0 {
                return Ok(());
            }
            let buffer = unsafe { self.render.GetBuffer(frames)? };
            if audible && !buffer.is_null() {
                let count = (frames as usize) * (self.format.channels as usize);
                let byte_len = (frames as usize) * (self.format.block_align as usize);
                let dst = unsafe { core::slice::from_raw_parts_mut(buffer, byte_len) };
                from_f32(self.format.sample_type, samples, dst, count);
                unsafe { self.render.ReleaseBuffer(frames, 0) }
            } else {
                unsafe {
                    self.render
                        .ReleaseBuffer(frames, AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)
                }
            }
        }
    }

    impl Drop for RenderTarget {
        fn drop(&mut self) {
            unsafe {
                let _ = self.client.Stop();
            }
        }
    }

    /// Plays a short mono chime on `device_id` so the user can identify USB vs Jack.
    pub fn play_test_tone(device_id: &str) -> windows::core::Result<()> {
        let sample_rate = 48_000_u32;
        let len = (sample_rate as usize) / 2; // 500 ms
        let mut tone = Vec::with_capacity(len);
        for i in 0..len {
            let t = i as f64 / f64::from(sample_rate);
            let freq = if t < 0.25 { 523.25 } else { 659.25 };
            let env = (t * 25.0).min(1.0) * ((0.5 - t) * 20.0).clamp(0.0, 1.0);
            tone.push((t * freq * core::f64::consts::TAU).sin() as f32 * env as f32 * 0.22);
        }
        play_mono_once(device_id, &tone, sample_rate)
    }

    /// Plays a mono f32 buffer once on `device_id`, resampling linearly if the device
    /// mix format differs from `src_rate`.
    pub fn play_mono_once(
        device_id: &str,
        mono: &[f32],
        src_rate: u32,
    ) -> windows::core::Result<()> {
        let _com = ComGuard::init_mta()?;
        let enumerator = create_enumerator()?;
        let target = RenderTarget::open(&enumerator, device_id)?;
        let dst_rate = target.format.sample_rate;
        let dst_ch = target.format.channels as usize;

        let step = f64::from(src_rate) / f64::from(dst_rate);
        let total_out_frames = ((mono.len() as f64) / step).ceil() as usize;
        let mut pos_out = 0_usize;
        let mut scratch = vec![0.0_f32; target.buffer_frames as usize * dst_ch];

        while pos_out < total_out_frames {
            let padding = target.current_padding()?;
            let free = target.queue_frames.saturating_sub(padding) as usize;
            if free == 0 {
                std::thread::sleep(Duration::from_millis(2));
                continue;
            }
            let write = free.min(total_out_frames - pos_out);
            for f in 0..write {
                let src_idx = (pos_out + f) as f64 * step;
                let i0 = src_idx.floor() as usize;
                let frac = (src_idx - i0 as f64) as f32;
                let s0 = mono.get(i0).copied().unwrap_or(0.0);
                let s1 = mono.get(i0 + 1).copied().unwrap_or(s0);
                let val = s0 + frac * (s1 - s0);
                for c in 0..dst_ch {
                    scratch[f * dst_ch + c] = val;
                }
            }
            target.write_frames(write as u32, &scratch[..write * dst_ch], true)?;
            pos_out += write;
        }
        // Let the tail drain out of the hardware queue.
        std::thread::sleep(Duration::from_millis(60));
        Ok(())
    }

    /// Captures `duration_ms` of mono audio from a microphone endpoint (or default mic).
    pub fn record_mono_f32(
        mic_id: Option<&str>,
        target_rate: u32,
        duration_ms: u64,
        stop: Arc<AtomicBool>,
    ) -> windows::core::Result<Vec<f32>> {
        let _com = ComGuard::init_mta()?;
        let enumerator = create_enumerator()?;
        let device = match mic_id {
            Some(id) if !id.is_empty() => open_device_by_id(&enumerator, id)?,
            _ => unsafe { enumerator.GetDefaultAudioEndpoint(eCapture, eConsole)? },
        };
        let client: IAudioClient = unsafe { device.Activate(CLSCTX_ALL, None)? };
        let mix_ptr = unsafe { client.GetMixFormat()? };
        let mix = MixFormatGuard::new(mix_ptr)?;
        let Some(format) = (unsafe { parse_mix_format(mix.as_ptr()) }) else {
            return Err(windows::core::Error::new(
                HRESULT(0x8889_0008_u32 as i32),
                "Unsupported microphone format",
            ));
        };
        unsafe {
            client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                0,
                CAPTURE_BUFFER_HNS,
                0,
                mix.as_ptr(),
                None,
            )?;
        }
        let capture: IAudioCaptureClient = unsafe { client.GetService()? };
        unsafe { client.Start()? };

        let deadline = Instant::now() + Duration::from_millis(duration_ms);
        let mut raw_mono =
            Vec::with_capacity((format.sample_rate as u64 * duration_ms / 1000) as usize);
        let mut scratch =
            vec![0.0_f32; (format.sample_rate as usize / 5) * format.channels as usize];

        while Instant::now() < deadline && !stop.load(Ordering::Acquire) {
            let next = unsafe { capture.GetNextPacketSize()? };
            if next == 0 {
                std::thread::sleep(Duration::from_millis(2));
                continue;
            }
            let mut data = core::ptr::null_mut();
            let mut frames = 0_u32;
            let mut flags = 0_u32;
            unsafe {
                capture.GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
            }
            let ch = format.channels as usize;
            let count = frames as usize * ch;
            let silent = (flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0;
            if silent || data.is_null() {
                raw_mono.resize(raw_mono.len() + frames as usize, 0.0);
            } else {
                let bytes = frames as usize * format.block_align as usize;
                let src = unsafe { core::slice::from_raw_parts(data, bytes) };
                let n = count.min(scratch.len());
                to_f32(format.sample_type, src, &mut scratch[..n], n);
                let avail_frames = n / ch;
                for f in 0..avail_frames {
                    let mut sum = 0.0_f32;
                    for c in 0..ch {
                        sum += scratch[f * ch + c];
                    }
                    raw_mono.push(sum / ch as f32);
                }
            }
            unsafe { capture.ReleaseBuffer(frames)? };
        }
        unsafe {
            let _ = client.Stop();
        }

        if format.sample_rate == target_rate || raw_mono.is_empty() {
            return Ok(raw_mono);
        }
        let step = f64::from(format.sample_rate) / f64::from(target_rate);
        let out_len = (raw_mono.len() as f64 / step).floor() as usize;
        let mut resampled = Vec::with_capacity(out_len);
        for i in 0..out_len {
            let pos = i as f64 * step;
            let idx = pos.floor() as usize;
            let frac = (pos - idx as f64) as f32;
            let s0 = raw_mono[idx];
            let s1 = raw_mono.get(idx + 1).copied().unwrap_or(s0);
            resampled.push(s0 + frac * (s1 - s0));
        }
        Ok(resampled)
    }
}

#[cfg(windows)]
pub use imp::*;

#[cfg(not(windows))]
pub fn list_render_devices() -> Result<Vec<AudioEndpoint>, &'static str> {
    Err("WASAPI is only available on Windows")
}

#[cfg(not(windows))]
pub fn list_capture_devices() -> Result<Vec<AudioEndpoint>, &'static str> {
    Err("WASAPI is only available on Windows")
}
