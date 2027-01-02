extern crate self as clannad_remake;
pub mod asset_data;
pub mod content;
pub mod gamepad;
#[cfg(target_os = "horizon")]
pub mod switch;
#[cfg(target_os = "horizon")]
pub mod switch_alloc;
#[cfg(target_os = "horizon")]
pub mod perf_log;

/// Records a start-up stage (the Switch buffers the timings in memory; no-op elsewhere).
#[inline]
/// Tune a worker thread's core affinity/priority (Switch only, no-op elsewhere).
#[inline]
pub fn tune_worker(_ideal: i32, _mask: u32, _priority: i32) {
    #[cfg(target_os = "horizon")]
    switch::tune_worker(_ideal, _mask, _priority);
}

/// Spawns a background worker. On the Switch it moves itself to cores 1/2 (`ideal` first,
/// mask 0b110) before running `f`: new threads otherwise start on the main thread's core 0
/// at the lowest priority, and core 3 is the system's. No-op tuning elsewhere.
pub fn spawn_worker<F, T>(
    builder: std::thread::Builder,
    ideal: i32,
    f: F,
) -> std::io::Result<std::thread::JoinHandle<T>>
where
    F: FnOnce() -> T + Send + 'static,
    T: Send + 'static,
{
    builder.spawn(move || {
        tune_worker(ideal, 0b110, 0);
        f()
    })
}

/// False only for the Switch .nro in applet mode (small heap): optional caches, prefetch and
/// extra decode workers stay small or off there. Always true elsewhere.
#[inline]
pub fn full_memory() -> bool {
    #[cfg(target_os = "horizon")]
    return switch::full_memory();
    #[cfg(not(target_os = "horizon"))]
    true
}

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
pub mod local_content;
pub mod overlay;
pub mod legacy;
pub mod legacy_cli;
pub mod profile;
pub mod captions;
pub mod movies;
pub mod credits;
pub mod direction;
pub mod persistence;
pub mod story;
pub mod assets {
    mod embedded { include!(concat!(env!("OUT_DIR"), "/chapter_assets.rs")); }
    pub use embedded::*;

    pub fn art(resource: &str) -> Option<&'static Art> {
        if let Some(content) = crate::content::active() {
            return content.artwork(resource);
        }
        embedded::art(resource)
    }

    pub fn music_bytes(resource: &str) -> Option<&'static [u8]> {
        if let Some(content) = crate::content::active() {
            return content.music(resource);
        }
        embedded::music_bytes(resource)
    }

    pub fn has_music(resource: &str) -> bool {
        crate::content::active().map_or_else(|| embedded::has_music(resource), |book| book.music_key(resource).is_some())
    }

    #[cfg(test)]
    pub fn standard_path(art: &Art) -> std::path::PathBuf {
        let root = std::path::Path::new("assets/art-q98");
        let manifest: serde_json::Value =
            serde_json::from_slice(&std::fs::read(root.join("manifest.json")).unwrap()).unwrap();
        let path = art.path.replace('\\', "/");
        let Some(id) = manifest["source_map"][&path].as_str() else {
            return art.path.into();
        };
        let entry = &manifest["results"][id];
        use sha2::{Digest, Sha256};
        let hash = format!("{:x}", Sha256::digest(std::fs::read(art.path).unwrap()));
        if entry["input_sha256"] != hash {
            return art.path.into();
        }
        root.join(entry["path"].as_str().unwrap())
    }

    /// Baked lighting belongs to its setting; the script keeps its original sprite ID.
    pub fn portrait_art(resource: &str, background: &str) -> Option<&'static Art> {
        if crate::content::active().is_some() {
            // These full-frame illustrations already include the foreground.
            return match background {
                "CG04A" | "CG04B" | "CG04D" => None,
                _ => art(resource),
            };
        }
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

#[cfg(any(target_os = "horizon", test))]
mod switch_saves;
