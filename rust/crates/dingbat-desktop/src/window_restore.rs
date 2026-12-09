//! window_restore.nim: whether dingbat opens fullscreen: it does when it
//! quit fullscreen and the platform's convention is to bring a window back
//! as the user left it.
//!
//! macOS: System Settings > Desktop & Dock > "Close windows when quitting
//! an application" (NSQuitAlwaysKeepsWindows, the inverse). SDL opts dingbat
//! out of AppKit's restoration (ApplePersistenceIgnoreState), so the setting
//! is read here. Windows and Linux have no such setting; apps there (browser
//! F11, games' display mode) come back as they were left.
//!
//! And, while running, whether the window is fullscreen however it got
//! there (`FullscreenTrack`).
#![forbid(unsafe_code)]

#[cfg(target_os = "macos")]
use crate::sys::cf::*;

/// macOS: NSQuitAlwaysKeepsWindows as read. Unset counts as "Close
/// windows" on, as NSUserDefaults' boolForKey reads it: opening windowed
/// when unsure is the smaller surprise.
pub fn restores_windows(keeps_windows: bool, is_set: bool) -> bool {
    is_set && keeps_windows
}

/// The platform asks apps to reopen their windows as they were at quit.
pub fn system_restores_windows() -> bool {
    #[cfg(target_os = "macos")]
    {
        let key = CFStringCreateWithCString("NSQuitAlwaysKeepsWindows", kCFStringEncodingUTF8);
        let Some(key) = key else { return false };
        let mut is_set = 0u8;
        // The app's own domain, then the global one, as NSUserDefaults reads it
        let keeps = CFPreferencesGetAppBooleanValue(key, kCFPreferencesCurrentApplication(), &mut is_set);
        CFRelease(key);
        restores_windows(keeps != 0, is_set != 0)
    }
    #[cfg(not(target_os = "macos"))]
    {
        true
    }
}

/// A crash or kill counts as quitting in the state last saved.
pub fn start_fullscreen(quit_fullscreen: bool, system_restores: bool) -> bool {
    quit_fullscreen && system_restores
}

// ── While running: the window's real fullscreen state ──

/// What the window really is, as window events read it, next to what the
/// app believes (`app.fullscreen`: the menu's checkmark and the saved flag).
/// macOS puts a window in a fullscreen Space from its green button or
/// Ctrl+Cmd+F without the app asking.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FullscreenTrack {
    pub seen: bool,  // the real state at the last reading
    pub refit: bool, // the window was to be sized to the picture while it was fullscreen: do it once it is a window again
}

dingbat_core::nim_enum! {
    pub enum FullscreenChange {
        fcNone,    // nothing to adopt
        fcEntered, // the OS made the window fullscreen
        fcLeft,    // the OS gave it back as a window
    }
}
pub use FullscreenChange::*;

/// One reading of the real state. Only a change counts: the app's own
/// toggles land late (macOS animates into and out of a Space), and a
/// reading taken before one lands must not undo it. A window starts
/// windowed, even one created fullscreen, which gets there by a transition
/// like any other.
pub fn observe(t: &mut FullscreenTrack, real: bool, believed: bool) -> FullscreenChange {
    if real == t.seen {
        return fcNone;
    }
    t.seen = real;
    if real == believed {
        fcNone
    } else if real {
        fcEntered
    } else {
        fcLeft
    }
}

/// Size the window to the picture now: it is a window again and a sizing
/// came while fullscreen (game load, SGB border, frame size); otherwise it
/// would come back the old game's shape.
pub fn take_refit(t: &mut FullscreenTrack, real: bool) -> bool {
    if t.refit && !real {
        t.refit = false;
        return true;
    }
    false
}
