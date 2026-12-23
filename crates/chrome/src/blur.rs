//! Asks the desktop to blur what shows through the window (`State::glass`).
//!
//! GPUI blurs only on its Wayland backend and we build the X11 one. KWin blurs X11 windows too,
//! also in a Wayland session, when they carry this property; other desktops ignore it.

use gpui::Window;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use x11rb::connection::Connection;
use x11rb::errors::ReplyError;
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _, PropMode};
use x11rb::wrapper::ConnectionExt as _;

const PROPERTY: &[u8] = b"_KDE_NET_WM_BLUR_BEHIND_REGION";

/// The window's X11 id, to tell other programs; `None` without X11 (tests).
pub fn x11_window(window: &Window) -> Option<u32> {
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Xcb(handle) => Some(handle.window.get()),
        _ => None,
    }
}

/// Best effort: without X11 (tests) or on an X error the desktop shows through sharp.
pub(crate) fn set(window: &Window, on: bool) {
    let Some(window) = x11_window(window) else {
        return;
    };
    // GPUI keeps its connection to itself, but any client may set a window's properties.
    let result = match x11rb::connect(None) {
        Ok((connection, _)) => request(&connection, window, on).map_err(|e| e.to_string()),
        Err(error) => Err(error.to_string()),
    };
    if let Err(error) = result {
        eprintln!("kivo: cannot set the blur behind the window: {error}");
    }
}

fn request(connection: &impl Connection, window: u32, on: bool) -> Result<(), ReplyError> {
    let property = connection.intern_atom(false, PROPERTY)?.reply()?.atom;
    if on {
        // No rectangles: the whole window, at any size.
        connection
            .change_property32(PropMode::REPLACE, window, property, AtomEnum::CARDINAL, &[])?
            .check()
    } else {
        connection.delete_property(window, property)?.check()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use x11rb::COPY_DEPTH_FROM_PARENT;
    use x11rb::protocol::xproto::{CreateWindowAux, WindowClass};

    #[test]
    #[ignore = "needs an X server; CI runs it under Xvfb"]
    fn the_window_carries_the_blur_hint_only_while_asked_for() {
        let (connection, screen) = x11rb::connect(None).unwrap();
        let root = connection.setup().roots[screen].root;
        let window = connection.generate_id().unwrap();
        connection
            .create_window(
                COPY_DEPTH_FROM_PARENT,
                window,
                root,
                0,
                0,
                10,
                10,
                0,
                WindowClass::INPUT_OUTPUT,
                0,
                &CreateWindowAux::new(),
            )
            .unwrap()
            .check()
            .unwrap();
        // The property's type and length, `None` without the property.
        let hint = || {
            let atom = connection
                .intern_atom(false, PROPERTY)
                .unwrap()
                .reply()
                .unwrap()
                .atom;
            let reply = connection
                .get_property(false, window, atom, AtomEnum::ANY, 0, 8)
                .unwrap()
                .reply()
                .unwrap();
            (reply.type_ != 0).then_some((reply.type_, reply.value_len))
        };
        assert_eq!(hint(), None);

        request(&connection, window, true).unwrap();
        assert_eq!(hint(), Some((AtomEnum::CARDINAL.into(), 0)));

        request(&connection, window, false).unwrap();
        assert_eq!(hint(), None);
    }
}
