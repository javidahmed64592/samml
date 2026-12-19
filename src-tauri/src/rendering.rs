//! Works around WebKitGTK drawing a blank window with NVIDIA graphics on
//! X11 (an X11 session, or XWayland).
//!
//! There, WebKit's DMA-BUF renderer fails ("Failed to create GBM buffer")
//! and the window stays empty. Setting `WEBKIT_DISABLE_DMABUF_RENDERER=1`
//! makes WebKit draw another way. That way is slower, so the variable is
//! set only when GTK will use X11 and the NVIDIA driver is loaded, and
//! never when the player has set it themselves (to anything). Native
//! Wayland draws fine with NVIDIA, so it keeps the faster renderer.

use std::ffi::OsStr;
use std::path::Path;

/// The variable that turns off WebKit's DMA-BUF renderer.
const DISABLE_DMABUF: &str = "WEBKIT_DISABLE_DMABUF_RENDERER";

/// Present while the NVIDIA kernel driver (proprietary or open) is loaded.
const NVIDIA_MODULE: &str = "/sys/module/nvidia";

/// Sets `WEBKIT_DISABLE_DMABUF_RENDERER=1` if this system needs it.
///
/// # Safety
///
/// Changes the process environment, so it must run before any other
/// thread starts: first thing in `main`.
pub unsafe fn apply_workaround() {
    let needed = needs_workaround(
        std::env::var_os(DISABLE_DMABUF).is_some(),
        std::env::var_os("GDK_BACKEND").as_deref(),
        std::env::var_os("WAYLAND_DISPLAY").as_deref(),
        Path::new(NVIDIA_MODULE).exists(),
    );
    if needed {
        // SAFETY: the caller guarantees no other thread is running.
        unsafe { std::env::set_var(DISABLE_DMABUF, "1") };
    }
}

/// Whether to turn the DMA-BUF renderer off: the player hasn't chosen,
/// GTK will use X11, and the NVIDIA driver is loaded.
fn needs_workaround(
    already_set: bool,
    gdk_backend: Option<&OsStr>,
    wayland_display: Option<&OsStr>,
    nvidia_loaded: bool,
) -> bool {
    !already_set && nvidia_loaded && uses_x11(gdk_backend, wayland_display)
}

/// Whether GTK will open an X11 display. `GDK_BACKEND` is a comma-separated
/// list GTK tries in order (`*` means its own order, Wayland first); without
/// it, GTK uses Wayland when there is a Wayland display, and X11 otherwise.
fn uses_x11(gdk_backend: Option<&OsStr>, wayland_display: Option<&OsStr>) -> bool {
    let wayland = wayland_display.is_some_and(|d| !d.is_empty());
    let backends = gdk_backend
        .and_then(OsStr::to_str)
        .map(str::trim)
        .filter(|b| !b.is_empty())
        .unwrap_or("*");
    for backend in backends.split(',').map(str::trim) {
        match backend {
            "x11" => return true,
            "wayland" if wayland => return false,
            "*" => return !wayland,
            _ => {}
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn x11(gdk_backend: Option<&str>, wayland_display: Option<&str>) -> bool {
        uses_x11(gdk_backend.map(OsStr::new), wayland_display.map(OsStr::new))
    }

    #[test]
    fn without_gdk_backend_gtk_prefers_a_wayland_display() {
        assert!(!x11(None, Some("wayland-1")));
        assert!(x11(None, None));
        assert!(
            x11(None, Some("")),
            "an empty WAYLAND_DISPLAY is no display"
        );
        assert!(x11(Some(""), Some("")));
    }

    #[test]
    fn gdk_backend_is_tried_in_order() {
        assert!(x11(Some("x11"), Some("wayland-1")));
        assert!(x11(Some("x11,wayland"), Some("wayland-1")));
        assert!(!x11(Some("wayland"), Some("wayland-1")));
        assert!(!x11(Some("wayland, x11"), Some("wayland-1")));
        assert!(
            x11(Some("wayland,x11"), None),
            "no Wayland display: falls to X11"
        );
        assert!(!x11(Some("*"), Some("wayland-1")));
        assert!(x11(Some("*"), None));
    }

    #[test]
    fn backends_that_open_no_x11_display_mean_no_x11() {
        assert!(!x11(Some("broadway"), None));
        assert!(!x11(Some("wayland"), None));
    }

    #[test]
    fn the_workaround_is_only_for_nvidia_on_x11_when_the_player_has_not_chosen() {
        let x11 = Some(OsStr::new("x11"));
        let display = Some(OsStr::new("wayland-1"));

        assert!(needs_workaround(false, x11, display, true));
        assert!(
            !needs_workaround(true, x11, display, true),
            "player's choice"
        );
        assert!(!needs_workaround(false, x11, display, false), "not NVIDIA");
        assert!(
            !needs_workaround(false, None, display, true),
            "native Wayland"
        );
    }
}
