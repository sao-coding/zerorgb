//! Not supported yet: the signal stays black.

use zerorgb_engine::signals::{ScreenGrid, SignalSource, SignalWriter};

pub struct Capture;

impl SignalSource for Capture {
    fn start(&self, _out: SignalWriter) -> Box<dyn Send> {
        Box::new(())
    }

    fn reset(&self, out: &SignalWriter) {
        out.set_screen(&ScreenGrid::default());
    }
}

pub fn list_displays() -> Vec<zerorgb_api::DisplayOption> {
    Vec::new()
}
