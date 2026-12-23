//! OS accessibility settings shared by every UI surface.

/// The user asked the OS to reduce motion: nothing may travel. Read on
/// every call so a change applies without a restart.
pub fn reduce_motion() -> bool {
    #[cfg(target_os = "macos")]
    {
        objc2_app_kit::NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}
