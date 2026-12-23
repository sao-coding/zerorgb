//! Region picker: a transparent full-monitor overlay window where the user drags a rectangle.
//! The frontend invokes `pick_region` and awaits the result; the overlay page reports back through
//! `finish_region_pick` (or the window is closed, which counts as a cancel).

use std::sync::Mutex;
use tauri::{
    AppHandle, Manager, PhysicalPosition, PhysicalSize, State, WebviewUrl, WebviewWindowBuilder,
    WindowEvent,
};
use tokio::sync::oneshot;

use crate::error::{internal_key, Result};
use crate::platform;

/// Window label of the overlay; the frontend renders the picker instead of the app in it.
pub const PICKER_WINDOW: &str = "region-picker";

type Picked = Option<[u32; 4]>;

#[derive(Default)]
pub struct PickerState {
    /// Where the pending pick reports to.
    reply: Mutex<Option<oneshot::Sender<Picked>>>,
    /// Physical size of the monitor being picked on.
    monitor: Mutex<Option<(u32, u32)>>,
}

impl PickerState {
    fn finish(&self, rect: Picked) {
        if let Some(tx) = self
            .reply
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
        {
            let _ = tx.send(rect);
        }
    }
}

/// Opens the overlay over the monitor at (`x`, `y`) of `width` x `height` physical pixels and
/// resolves to the chosen `[x, y, w, h]` relative to the monitor, or `None` when cancelled.
#[tauri::command]
pub async fn pick_region(
    app: AppHandle,
    state: State<'_, PickerState>,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
) -> Result<Picked> {
    if let Some(old) = app.get_webview_window(PICKER_WINDOW) {
        let _ = old.close();
    }
    let (tx, rx) = oneshot::channel();
    state.finish(None);
    *state
        .reply
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(tx);
    *state
        .monitor
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some((width, height));

    let main = app.get_webview_window("main");
    if let Some(m) = &main {
        platform::put_away(m);
    }
    let built =
        WebviewWindowBuilder::new(&app, PICKER_WINDOW, WebviewUrl::App("index.html".into()))
            .title("zerorgb")
            .decorations(false)
            .transparent(true)
            .always_on_top(true)
            .skip_taskbar(true)
            .resizable(false)
            .shadow(false)
            .visible(false)
            .build();
    let win = match built {
        Ok(w) => w,
        Err(e) => {
            if let Some(m) = &main {
                platform::bring_back(m);
            }
            return Err(internal_key(
                "errors.settings.regionPickerFailed",
                format!("cannot open the region picker: {e}"),
            )
            .with_param("detail", e.to_string()));
        }
    };
    let handle = app.clone();
    win.on_window_event(move |ev| {
        if matches!(ev, WindowEvent::Destroyed) {
            handle.state::<PickerState>().finish(None);
        }
    });
    // Physical placement: the window may be created on a monitor with another scale factor.
    let _ = win.set_position(PhysicalPosition::new(x, y));
    let _ = win.set_size(PhysicalSize::new(width, height));
    let _ = win.set_position(PhysicalPosition::new(x, y));
    let _ = win.show();
    platform::cover_monitor(&win, (x, y), (width, height));
    let _ = win.set_focus();

    let picked = rx.await.unwrap_or(None);
    if let Some(m) = &main {
        platform::bring_back(m);
    }
    Ok(picked)
}

/// Physical size of the monitor the overlay covers.
#[tauri::command]
pub fn region_pick_monitor(state: State<'_, PickerState>) -> Option<(u32, u32)> {
    *state
        .monitor
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Called by the overlay: the chosen rectangle in physical pixels relative to the monitor, or
/// `None` to cancel. Closes the overlay.
#[tauri::command]
pub fn finish_region_pick(app: AppHandle, state: State<'_, PickerState>, rect: Picked) {
    state.finish(rect);
    if let Some(w) = app.get_webview_window(PICKER_WINDOW) {
        platform::close_picker(&w);
    }
}
