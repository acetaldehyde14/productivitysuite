//! Opens the main window at a size that fits the screen it is on.
//!
//! The window starts hidden (`visible: false` in `tauri.conf.json`) so it
//! never flashes at a size that runs off a small or highly scaled screen,
//! such as a 1366x768 laptop at 125%. Sizes here are logical pixels, so
//! Windows display scaling is already taken into account.

use tauri::{LogicalSize, WebviewWindow};

/// The size the layout is designed for.
const PREFERRED: (f64, f64) = (1280.0, 820.0);
/// Room left around a normal window for the desktop and title bar.
const MARGIN: f64 = 40.0;

#[derive(Debug, PartialEq)]
enum Plan {
    Maximize,
    Size(f64, f64),
}

/// `avail` is the monitor's work area (screen minus taskbar) in logical
/// pixels.
fn plan(avail: (f64, f64)) -> Plan {
    if avail.0 < PREFERRED.0 + MARGIN || avail.1 < PREFERRED.1 + MARGIN {
        Plan::Maximize
    } else {
        Plan::Size(PREFERRED.0, PREFERRED.1)
    }
}

/// Sizes, places and shows the window. Never fails: if the screen cannot
/// be read, the window keeps its configured size.
pub fn fit_and_show(window: &WebviewWindow) {
    let monitor = window
        .current_monitor()
        .ok()
        .flatten()
        .or_else(|| window.primary_monitor().ok().flatten());
    if let Some(m) = monitor {
        let scale = m.scale_factor();
        let area = m.work_area().size;
        let avail = (area.width as f64 / scale, area.height as f64 / scale);
        let plan = plan(avail);
        tracing::info!(scale, ?avail, ?plan, "fitting window to screen");
        let res = match plan {
            Plan::Maximize => window.maximize(),
            Plan::Size(w, h) => window
                .set_size(LogicalSize::new(w, h))
                .and_then(|_| window.center()),
        };
        if let Err(e) = res {
            tracing::warn!(error = %e, "could not size the window");
        }
    }
    if let Err(e) = window.show() {
        tracing::error!(error = %e, "could not show the window");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn big_screen_gets_the_normal_size() {
        // 1920x1080 at 100%, taskbar 40px.
        assert_eq!(plan((1920.0, 1040.0)), Plan::Size(1280.0, 820.0));
    }

    #[test]
    fn small_or_scaled_screen_is_maximized() {
        // 1920x1080 at 150%.
        assert_eq!(plan((1280.0, 693.0)), Plan::Maximize);
        // 1366x768 at 100%.
        assert_eq!(plan((1366.0, 728.0)), Plan::Maximize);
        // 1366x768 at 125%.
        assert_eq!(plan((1093.0, 582.0)), Plan::Maximize);
    }
}
