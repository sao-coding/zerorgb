//! The active X11 window. In a Wayland session this only sees XWayland windows.

use std::sync::Arc;
use std::thread::JoinHandle;

use x11rb::connection::Connection;
use x11rb::protocol::xproto::{
    AtomEnum, ChangeWindowAttributesAux, ClientMessageEvent, ConnectionExt, CreateWindowAux,
    EventMask, Window, WindowClass,
};
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;

use super::{process_name, Foreground};

type XResult<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

x11rb::atom_manager! {
    Atoms: AtomsCookie {
        _NET_ACTIVE_WINDOW,
        _NET_WM_PID,
        ZERORGB_STOP,
    }
}

/// Ends the thread when dropped.
pub(super) struct Watch {
    hook: Arc<Hook>,
    join: Option<JoinHandle<()>>,
}

impl Drop for Watch {
    fn drop(&mut self) {
        if let Err(e) = self.hook.request_stop() {
            // The X server is gone, which ends the thread as well.
            tracing::debug!("auto-profile: {e}");
        }
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

struct Hook {
    conn: RustConnection,
    root: Window,
    /// Never shown; only receives the stop message.
    mailbox: Window,
    atoms: Atoms,
}

impl Hook {
    fn new() -> XResult<Self> {
        let (conn, screen) = x11rb::connect(None)?;
        let root = conn.setup().roots[screen].root;
        let atoms = Atoms::new(&conn)?.reply()?;
        conn.change_window_attributes(
            root,
            &ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE),
        )?
        .check()?;
        let mailbox = conn.generate_id()?;
        conn.create_window(
            0,
            mailbox,
            root,
            0,
            0,
            1,
            1,
            0,
            WindowClass::INPUT_ONLY,
            x11rb::COPY_FROM_PARENT,
            &CreateWindowAux::new(),
        )?
        .check()?;
        Ok(Self {
            conn,
            root,
            mailbox,
            atoms,
        })
    }

    fn request_stop(&self) -> XResult<()> {
        let msg = ClientMessageEvent::new(32, self.mailbox, self.atoms.ZERORGB_STOP, [0u32; 5]);
        // An empty mask delivers to the client that created the window: this one.
        self.conn
            .send_event(false, self.mailbox, EventMask::NO_EVENT, msg)?;
        self.conn.flush()?;
        Ok(())
    }

    fn property(&self, window: Window, atom: u32, kind: AtomEnum) -> XResult<Option<u32>> {
        let reply = self
            .conn
            .get_property(false, window, atom, kind, 0, 1)?
            .reply()?;
        let value = reply.value32().and_then(|mut v| v.next());
        Ok(value.filter(|v| *v != 0))
    }

    /// Program owning the active window; `None` when there is none or it cannot be told.
    fn active_program(&self) -> Option<String> {
        let window = self
            .property(self.root, self.atoms._NET_ACTIVE_WINDOW, AtomEnum::WINDOW)
            .ok()??;
        // The window may be closed by now, which is an X error and means "nothing".
        let pid = self
            .property(window, self.atoms._NET_WM_PID, AtomEnum::CARDINAL)
            .ok()??;
        process_name(pid)
    }

    fn run(&self, foreground: &Foreground) -> XResult<()> {
        foreground.set_x11(self.active_program());
        loop {
            match self.conn.wait_for_event()? {
                Event::PropertyNotify(e) if e.atom == self.atoms._NET_ACTIVE_WINDOW => {
                    foreground.set_x11(self.active_program());
                }
                Event::ClientMessage(e) if e.type_ == self.atoms.ZERORGB_STOP => return Ok(()),
                _ => {}
            }
        }
    }
}

pub(super) fn watch(foreground: Arc<Foreground>) -> Option<Watch> {
    let hook = match Hook::new() {
        Ok(h) => Arc::new(h),
        Err(e) => {
            tracing::info!("auto-profile: no X11 display to watch ({e})");
            return None;
        }
    };
    let worker = Arc::clone(&hook);
    let join = std::thread::Builder::new()
        .name("zerorgb-fg-x11".into())
        .spawn(move || match worker.run(&foreground) {
            Ok(()) => tracing::debug!("auto-profile: X11 watch stopped"),
            Err(e) => {
                tracing::warn!("auto-profile: X11 watch ended: {e}");
                foreground.set_x11(None);
            }
        })
        .map_err(|e| tracing::error!("failed to spawn foreground hook thread: {e}"))
        .ok()?;
    Some(Watch {
        hook,
        join: Some(join),
    })
}
