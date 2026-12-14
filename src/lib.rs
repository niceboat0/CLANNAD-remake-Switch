extern crate self as clannad_remake;
pub mod asset_data;
pub mod local_content;
pub mod legacy;
pub mod gamepad;
pub mod legacy_cli;
#[cfg(target_os = "horizon")]
pub mod switch;
#[cfg(target_os = "horizon")]
pub mod switch_alloc;

/// Records a start-up stage (the Switch buffers the timings in memory; no-op elsewhere).
#[inline]
pub fn startup_mark(_stage: &str) {
    #[cfg(target_os = "horizon")]
    switch::startup_mark(_stage);
}

/// Writes the buffered start-up timings to the SD card (no-op elsewhere). Called at a few
/// checkpoints, on quit and on a fatal error — not on every mark.
#[inline]
pub fn startup_flush() {
    #[cfg(target_os = "horizon")]
    switch::startup_flush();
}
/// Extra delay before the title buttons accept input (`menu-hold.txt` on the Switch; 0 elsewhere).
#[inline]
pub fn menu_hold_ms() -> u64 {
    #[cfg(target_os = "horizon")]
    return switch::menu_hold_ms();
    #[cfg(not(target_os = "horizon"))]
    return 0;
}

/// Start timing one asset read. Returns `None` unless the Switch build has the `io-trace`
/// flag, so callers do no extra work when it is off.
#[inline]
pub fn io_trace_start() -> Option<std::time::Instant> {
    #[cfg(target_os = "horizon")]
    return switch::io_trace_start();
    #[cfg(not(target_os = "horizon"))]
    return None;
}

/// Record one asset read. Call it **outside** the asset cache lock (see `switch::io_trace_end`).
#[inline]
pub fn io_trace_end(_started: Option<std::time::Instant>, _what: &str, _bytes: usize) {
    #[cfg(target_os = "horizon")]
    switch::io_trace_end(_started, _what, _bytes);
}

pub mod profile;
pub mod captions;
pub mod movies;
pub mod credits;
pub mod direction;
pub mod persistence;
pub mod story;
pub mod assets {
    include!(concat!(env!("OUT_DIR"), "/chapter_assets.rs"));

    #[cfg(test)]
    pub fn standard_path(art: &Art) -> std::path::PathBuf {
        if !art.resource.starts_with("CG") {
            return art.path.into();
        }
        let root = std::path::Path::new("assets/art-q98");
        let manifest: serde_json::Value =
            serde_json::from_slice(&std::fs::read(root.join("manifest.json")).unwrap()).unwrap();
        let id = manifest["source_map"][art.path.replace('\\', "/")].as_str().unwrap();
        root.join(manifest["results"][id]["path"].as_str().unwrap())
    }

    /// Baked lighting belongs to its setting; the script keeps its original sprite ID.
    pub fn portrait_art(resource: &str, background: &str) -> Option<&'static Art> {
        const RIGHT_WINDOW: [(&str, &str); 6] = [
            ("CGNG13Z", "CGNG13Z_WINDOW_RIGHT"),
            ("CGNG16", "CGNG16_WINDOW_RIGHT"),
            ("CGNG16Z", "CGNG16Z_WINDOW_RIGHT"),
            ("CGNG17Z", "CGNG17Z_WINDOW_RIGHT"),
            ("CGNG31", "CGNG31_WINDOW_RIGHT"),
            ("CGNG33", "CGNG33_WINDOW_RIGHT"),
        ];
        let resource = if background.eq_ignore_ascii_case("BG018") {
            RIGHT_WINDOW
                .iter()
                .find(|(original, _)| original.eq_ignore_ascii_case(resource))
                .map_or(resource, |(_, variant)| *variant)
        } else {
            resource
        };
        art(resource)
    }
}
