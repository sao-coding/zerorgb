//! Screen capture for the `ScreenGrid` signal: DXGI Desktop Duplication of the primary output.
//!
//! The capture thread exists only while the signal has subscribers (see
//! `zerorgb_engine::signals`); dropping the last subscription joins it and releases the
//! duplication. Frames never leave the GPU in full: each desktop frame is copied into a texture
//! with a mip chain, the GPU box-filters it down to a level of at least 64x36 pixels, and only
//! that small level is read back and averaged into the grid. Capture runs at most 60 times a
//! second. A lost duplication (display mode change, UAC / secure desktop, fullscreen switch,
//! GPU reset) is recreated with backoff; while it is down the last grid is kept for a second,
//! then the signal reads black.

use zerorgb_engine::signals::{SignalKind, SignalSource};

/// Monitors attached to the desktop, for the monitor choice of screen effects.
pub fn list_displays() -> Vec<zerorgb_api::DisplayOption> {
    #[cfg(windows)]
    return imp::list_displays();
    #[cfg(not(windows))]
    Vec::new()
}

/// Registers the source for `SignalKind::ScreenGrid` where this build supports it.
pub fn register(sources: &mut Vec<(SignalKind, Box<dyn SignalSource>)>) {
    #[cfg(windows)]
    sources.push((SignalKind::ScreenGrid, Box::new(imp::Duplication)));
    #[cfg(not(windows))]
    let _ = sources;
}

#[cfg(windows)]
// The windows crate takes raw out-pointers; `&mut local` is the idiomatic way to pass them.
#[allow(clippy::borrow_as_ptr)]
mod imp {
    use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};
    use std::collections::HashMap;
    use std::mem::size_of;
    use std::thread::JoinHandle;
    use std::time::{Duration, Instant};
    use windows::core::Interface;
    use windows::Win32::Devices::Display::{
        DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes, QueryDisplayConfig,
        DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
        DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_SOURCE_DEVICE_NAME,
        DISPLAYCONFIG_TARGET_DEVICE_NAME, QDC_ONLY_ACTIVE_PATHS,
    };
    use windows::Win32::Foundation::{ERROR_SUCCESS, HMODULE};
    use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_11_0};
    use windows::Win32::Graphics::Direct3D11::{
        D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11ShaderResourceView,
        ID3D11Texture2D, D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_BOX,
        D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAPPED_SUBRESOURCE,
        D3D11_MAP_READ, D3D11_RESOURCE_MISC_GENERATE_MIPS, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC,
        D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING,
    };
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, IDXGIAdapter, IDXGIFactory1, IDXGIOutput, IDXGIOutput1,
        IDXGIOutputDuplication, IDXGIResource, DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_WAIT_TIMEOUT,
        DXGI_OUTDUPL_FRAME_INFO, DXGI_OUTPUT_DESC,
    };
    use zerorgb_engine::signals::{ScreenGrid, SignalSource, SignalWriter, GRID_COLS, GRID_ROWS};

    /// Longest wait for a new desktop frame before checking the stop signal.
    const ACQUIRE_TIMEOUT_MS: u32 = 100;
    /// At most 60 captures per second.
    const MIN_INTERVAL: Duration = Duration::from_millis(16);
    const RETRY_MIN: Duration = Duration::from_millis(250);
    const RETRY_MAX: Duration = Duration::from_secs(5);
    /// How long the last grid stays published while the duplication is down.
    const STALE_AFTER: Duration = Duration::from_secs(1);

    pub struct Duplication;

    impl SignalSource for Duplication {
        fn start(&self, out: SignalWriter) -> Box<dyn Send> {
            let (stop_tx, stop_rx) = crossbeam_channel::bounded::<()>(0);
            let join = std::thread::Builder::new()
                .name("zerorgb-screen".into())
                .spawn(move || run(&out, &stop_rx))
                .map_err(|e| tracing::warn!("screen: cannot spawn capture thread: {e}"))
                .ok();
            Box::new(Guard {
                stop: Some(stop_tx),
                join,
            })
        }

        fn reset(&self, out: &SignalWriter) {
            out.set_screen(&ScreenGrid::default());
        }
    }

    struct Guard {
        stop: Option<Sender<()>>,
        join: Option<JoinHandle<()>>,
    }

    impl Drop for Guard {
        fn drop(&mut self) {
            drop(self.stop.take());
            if let Some(j) = self.join.take() {
                let _ = j.join();
            }
        }
    }

    /// Why a capture session ended.
    enum Ended {
        Stopped,
        Failed(String),
    }

    fn run(out: &SignalWriter, stop: &Receiver<()>) {
        let mut retry = RETRY_MIN;
        let mut down_since: Option<Instant> = None;
        let mut blanked = false;
        loop {
            let chosen = out.settings().display;
            match Session::open(chosen.as_deref()) {
                Ok(mut session) => {
                    tracing::info!(
                        "screen: capturing {}",
                        chosen.as_deref().unwrap_or("the primary output")
                    );
                    blanked = false;
                    match session.run(out, stop) {
                        Ended::Stopped => return,
                        Ended::Failed(why) => {
                            tracing::info!("screen: capture lost ({why}), reopening");
                            retry = RETRY_MIN;
                            down_since = Some(Instant::now());
                        }
                    }
                }
                Err(why) => {
                    tracing::debug!("screen: cannot open the primary output: {why}");
                    down_since.get_or_insert_with(Instant::now);
                }
            }
            if !blanked && down_since.is_some_and(|t| t.elapsed() >= STALE_AFTER) {
                out.set_screen(&ScreenGrid::default());
                blanked = true;
            }
            match stop.recv_timeout(retry) {
                Err(RecvTimeoutError::Timeout) => retry = (retry * 2).min(RETRY_MAX),
                _ => return,
            }
        }
    }

    /// One duplication of the primary output with the textures needed to shrink its frames.
    struct Session {
        /// The monitor this session was opened for (`None` = primary).
        display: Option<String>,
        device: ID3D11Device,
        context: ID3D11DeviceContext,
        dup: IDXGIOutputDuplication,
        reduce: Option<Reducer>,
        /// Capture rectangle `[x, y, w, h]` in pixels (`None` = whole monitor).
        region: Option<[u32; 4]>,
        /// Named region, resolved against the frame size on every frame (wins over `region`).
        region_preset: Option<String>,
    }

    /// Mip-chain texture the desktop frame is copied into, plus the small staging texture the
    /// chosen level is read back through. Rebuilt when the desktop size changes.
    struct Reducer {
        width: u32,
        height: u32,
        level: u32,
        mips: ID3D11Texture2D,
        mips_view: ID3D11ShaderResourceView,
        staging: ID3D11Texture2D,
        level_width: usize,
        level_height: usize,
    }

    fn err(e: &windows::core::Error) -> String {
        format!("{e}")
    }

    fn device_name(desc: &DXGI_OUTPUT_DESC) -> String {
        let n = desc
            .DeviceName
            .iter()
            .position(|c| *c == 0)
            .unwrap_or(desc.DeviceName.len());
        String::from_utf16_lossy(&desc.DeviceName[..n])
    }

    /// Every output attached to the desktop with the adapter that drives it.
    fn outputs() -> Result<Vec<(IDXGIAdapter, IDXGIOutput, DXGI_OUTPUT_DESC)>, String> {
        // SAFETY: plain COM enumeration; out-pointers are locals.
        unsafe {
            let factory: IDXGIFactory1 = CreateDXGIFactory1().map_err(|e| err(&e))?;
            let mut found = Vec::new();
            for a in 0.. {
                let Ok(adapter) = factory.EnumAdapters1(a) else {
                    break;
                };
                for o in 0.. {
                    let Ok(output) = adapter.EnumOutputs(o) else {
                        break;
                    };
                    let Ok(desc) = output.GetDesc() else { continue };
                    if desc.AttachedToDesktop.as_bool() {
                        found.push((
                            adapter.cast::<IDXGIAdapter>().map_err(|e| err(&e))?,
                            output,
                            desc,
                        ));
                    }
                }
            }
            Ok(found)
        }
    }

    fn is_primary(desc: &DXGI_OUTPUT_DESC) -> bool {
        desc.DesktopCoordinates.left == 0 && desc.DesktopCoordinates.top == 0
    }

    /// EDID friendly names by GDI device name (`\\.\DISPLAY1`), from the display configuration.
    fn friendly_names() -> HashMap<String, String> {
        let mut out = HashMap::new();
        // SAFETY: the buffers are sized by GetDisplayConfigBufferSizes and the request packets
        // are zero-initialised structs with their header type and size set.
        unsafe {
            let (mut paths, mut modes) = (0u32, 0u32);
            if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut paths, &mut modes)
                != ERROR_SUCCESS
            {
                return out;
            }
            let mut path_buf = vec![DISPLAYCONFIG_PATH_INFO::default(); paths as usize];
            let mut mode_buf = vec![DISPLAYCONFIG_MODE_INFO::default(); modes as usize];
            if QueryDisplayConfig(
                QDC_ONLY_ACTIVE_PATHS,
                &mut paths,
                path_buf.as_mut_ptr(),
                &mut modes,
                mode_buf.as_mut_ptr(),
                None,
            ) != ERROR_SUCCESS
            {
                return out;
            }
            for p in &path_buf[..paths as usize] {
                let mut src = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
                src.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
                src.header.size = size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32;
                src.header.adapterId = p.sourceInfo.adapterId;
                src.header.id = p.sourceInfo.id;
                if DisplayConfigGetDeviceInfo(&mut src.header) != 0 {
                    continue;
                }
                let mut tgt = DISPLAYCONFIG_TARGET_DEVICE_NAME::default();
                tgt.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME;
                tgt.header.size = size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32;
                tgt.header.adapterId = p.targetInfo.adapterId;
                tgt.header.id = p.targetInfo.id;
                if DisplayConfigGetDeviceInfo(&mut tgt.header) != 0 {
                    continue;
                }
                let utf16 = |s: &[u16]| {
                    let n = s.iter().position(|c| *c == 0).unwrap_or(s.len());
                    String::from_utf16_lossy(&s[..n]).trim().to_owned()
                };
                let name = utf16(&tgt.monitorFriendlyDeviceName);
                if !name.is_empty() {
                    out.insert(utf16(&src.viewGdiDeviceName), name);
                }
            }
        }
        out
    }

    pub fn list_displays() -> Vec<zerorgb_api::DisplayOption> {
        let friendly = friendly_names();
        let mut list: Vec<zerorgb_api::DisplayOption> = outputs()
            .unwrap_or_default()
            .iter()
            .map(|(_, _, d)| {
                let id = device_name(d);
                let width = (d.DesktopCoordinates.right - d.DesktopCoordinates.left).max(0) as u32;
                let height = (d.DesktopCoordinates.bottom - d.DesktopCoordinates.top).max(0) as u32;
                let label = friendly.get(&id).cloned().unwrap_or_else(|| {
                    id.trim_start_matches('\\')
                        .trim_start_matches('.')
                        .trim_start_matches('\\')
                        .to_owned()
                });
                zerorgb_api::DisplayOption {
                    name: format!("{label} ({width}\u{d7}{height})"),
                    id,
                    width,
                    height,
                    primary: is_primary(d),
                    x: d.DesktopCoordinates.left,
                    y: d.DesktopCoordinates.top,
                }
            })
            .collect();
        list.sort_by(|a, b| b.primary.cmp(&a.primary).then(a.id.cmp(&b.id)));
        list
    }

    impl Session {
        fn open(display: Option<&str>) -> Result<Self, String> {
            let mut all = outputs()?;
            // The chosen monitor, else the primary one (at the desktop origin).
            let pick = display
                .and_then(|id| all.iter().position(|(_, _, d)| device_name(d) == id))
                .or_else(|| all.iter().position(|(_, _, d)| is_primary(d)))
                .ok_or("no output")?;
            let (adapter, output, _) = all.swap_remove(pick);
            // SAFETY: plain COM calls on interfaces we own; every out-pointer refers to a local
            // that lives across the call.
            unsafe {
                let mut device = None;
                let mut context = None;
                D3D11CreateDevice(
                    &adapter,
                    D3D_DRIVER_TYPE_UNKNOWN,
                    HMODULE::default(),
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    Some(&[D3D_FEATURE_LEVEL_11_0]),
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    None,
                    Some(&mut context),
                )
                .map_err(|e| err(&e))?;
                let (device, context) = device.zip(context).ok_or("no D3D11 device")?;
                let output1: IDXGIOutput1 = output.cast().map_err(|e| err(&e))?;
                let dup = output1.DuplicateOutput(&device).map_err(|e| err(&e))?;
                Ok(Self {
                    display: display.map(str::to_owned),
                    region: None,
                    region_preset: None,
                    device,
                    context,
                    dup,
                    reduce: None,
                })
            }
        }

        fn run(&mut self, out: &SignalWriter, stop: &Receiver<()>) -> Ended {
            let mut last = Instant::now()
                .checked_sub(MIN_INTERVAL)
                .unwrap_or_else(Instant::now);
            loop {
                // Throttle: DXGI hands out the latest accumulated frame, so waiting loses nothing.
                let wait = MIN_INTERVAL.saturating_sub(last.elapsed());
                match stop.recv_timeout(wait) {
                    Err(RecvTimeoutError::Timeout) => {}
                    _ => return Ended::Stopped,
                }
                let settings = out.settings();
                if settings.display != self.display {
                    return Ended::Failed("monitor changed".into());
                }
                self.region = settings.region;
                self.region_preset = settings.region_preset;
                // SAFETY: `dup` is a live duplication; the out-pointers are locals.
                let acquired = unsafe {
                    let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
                    let mut resource: Option<IDXGIResource> = None;
                    self.dup
                        .AcquireNextFrame(ACQUIRE_TIMEOUT_MS, &mut info, &mut resource)
                        .map(|()| (info, resource))
                };
                let (info, resource) = match acquired {
                    Ok(v) => v,
                    Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => continue,
                    Err(e) if e.code() == DXGI_ERROR_ACCESS_LOST => {
                        return Ended::Failed("access lost".into());
                    }
                    Err(e) => return Ended::Failed(err(&e)),
                };
                last = Instant::now();
                // Frames that only moved the mouse pointer carry no new picture.
                let result = if info.LastPresentTime == 0 {
                    Ok(None)
                } else {
                    resource
                        .ok_or_else(|| "frame without a resource".to_owned())
                        .and_then(|r| self.reduce_frame(&r))
                        .map(Some)
                };
                // SAFETY: a frame was acquired above and not released yet.
                let released = unsafe { self.dup.ReleaseFrame() };
                match result {
                    Ok(Some(grid)) => out.set_screen(&grid),
                    Ok(None) => {}
                    Err(why) => return Ended::Failed(why),
                }
                if let Err(e) = released {
                    return Ended::Failed(err(&e));
                }
            }
        }

        /// Shrink one desktop frame on the GPU and read back only the small result.
        fn reduce_frame(&mut self, resource: &IDXGIResource) -> Result<ScreenGrid, String> {
            let frame: ID3D11Texture2D = resource.cast().map_err(|e| err(&e))?;
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            // SAFETY: `desc` is a local out-parameter.
            unsafe { frame.GetDesc(&mut desc) };
            if desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM {
                return Err(format!("unsupported desktop format {:?}", desc.Format));
            }
            // Capture rectangle clamped to the frame; empty or outside = whole frame.
            let preset = self.region_preset.as_deref().and_then(|p| {
                zerorgb_engine::signals::region_preset_rect(p, desc.Width, desc.Height)
            });
            let (x0, y0, w, h) = match preset.or(self.region) {
                Some([x, y, w, h]) if x < desc.Width && y < desc.Height && w > 0 && h > 0 => {
                    (x, y, w.min(desc.Width - x), h.min(desc.Height - y))
                }
                _ => (0, 0, desc.Width, desc.Height),
            };
            let crop = D3D11_BOX {
                left: x0,
                top: y0,
                front: 0,
                right: x0 + w,
                bottom: y0 + h,
                back: 1,
            };
            let stale = self
                .reduce
                .as_ref()
                .is_none_or(|r| r.width != w || r.height != h);
            if stale {
                self.reduce = Some(Reducer::new(&self.device, w, h)?);
            }
            let r = self.reduce.as_ref().ok_or("no reducer")?;
            // SAFETY: all resources belong to this device; the mapped pointer is only read while
            // mapped, within `RowPitch * level_height` bytes.
            unsafe {
                self.context
                    .CopySubresourceRegion(&r.mips, 0, 0, 0, 0, &frame, 0, Some(&crop));
                self.context.GenerateMips(&r.mips_view);
                self.context
                    .CopySubresourceRegion(&r.staging, 0, 0, 0, 0, &r.mips, r.level, None);
                let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                self.context
                    .Map(&r.staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                    .map_err(|e| err(&e))?;
                let pitch = mapped.RowPitch as usize;
                let bytes =
                    std::slice::from_raw_parts(mapped.pData.cast::<u8>(), pitch * r.level_height);
                let grid = ScreenGrid::from_bgra(bytes, r.level_width, r.level_height, pitch);
                self.context.Unmap(&r.staging, 0);
                Ok(grid)
            }
        }
    }

    impl Reducer {
        fn new(device: &ID3D11Device, width: u32, height: u32) -> Result<Self, String> {
            // Largest mip level that still has at least one pixel per grid cell.
            let mut level = 0;
            while (width >> (level + 1)) >= GRID_COLS as u32
                && (height >> (level + 1)) >= GRID_ROWS as u32
            {
                level += 1;
            }
            let level_width = (width >> level).max(1);
            let level_height = (height >> level).max(1);
            let mut mips_desc = D3D11_TEXTURE2D_DESC {
                Width: width,
                Height: height,
                MipLevels: level + 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32,
                CPUAccessFlags: 0,
                MiscFlags: D3D11_RESOURCE_MISC_GENERATE_MIPS.0 as u32,
            };
            let mut staging_desc = mips_desc;
            staging_desc.Width = level_width;
            staging_desc.Height = level_height;
            staging_desc.MipLevels = 1;
            staging_desc.Usage = D3D11_USAGE_STAGING;
            staging_desc.BindFlags = 0;
            staging_desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            staging_desc.MiscFlags = 0;
            mips_desc.MipLevels = level + 1;
            // SAFETY: descriptors and out-pointers are locals.
            unsafe {
                let mut mips = None;
                device
                    .CreateTexture2D(&mips_desc, None, Some(&mut mips))
                    .map_err(|e| err(&e))?;
                let mips = mips.ok_or("no mip texture")?;
                let mut mips_view = None;
                device
                    .CreateShaderResourceView(&mips, None, Some(&mut mips_view))
                    .map_err(|e| err(&e))?;
                let mut staging = None;
                device
                    .CreateTexture2D(&staging_desc, None, Some(&mut staging))
                    .map_err(|e| err(&e))?;
                Ok(Self {
                    width,
                    height,
                    level,
                    mips,
                    mips_view: mips_view.ok_or("no mip view")?,
                    staging: staging.ok_or("no staging texture")?,
                    level_width: level_width as usize,
                    level_height: level_height as usize,
                })
            }
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    #[test]
    fn display_names_include_the_size() {
        for d in super::list_displays() {
            println!("{d:?}");
            assert!(
                d.name.contains(" (") && d.name.contains('\u{d7}'),
                "{}",
                d.name
            );
            assert!(d.width > 0 && d.height > 0);
        }
    }
}
