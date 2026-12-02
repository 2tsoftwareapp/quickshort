//! Name of the application in front of the user at capture time —
//! provenance metadata for the library index. Only macOS reports one.

#[cfg(target_os = "macos")]
pub fn frontmost_app_name() -> Option<String> {
    use objc2::rc::Retained;
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSRunningApplication, NSWorkspace};
    MainThreadMarker::new()?;
    let app: Option<Retained<NSRunningApplication>> =
        NSWorkspace::sharedWorkspace().frontmostApplication();
    app.and_then(|a| a.localizedName().map(|n| n.to_string()))
}

#[cfg(not(target_os = "macos"))]
pub fn frontmost_app_name() -> Option<String> {
    None
}
