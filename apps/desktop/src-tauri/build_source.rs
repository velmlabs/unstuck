//! Whether the phone driver in `binaries` was built from the same copy of `computer-use` as the engine beside it. Used
//! by build.rs, and by the tests of the app. scripts/release/computer-use-source.mjs makes the two files.
use std::path::Path;

pub const OTHER: &str = "driver.jar and plan6 in binaries were not built from the same sources, and the engine refuses such a driver; build both again with: pnpm --filter @velmlabs/unstuck-desktop stage:sidecar";

pub fn fits(binaries: &Path) -> bool {
    let source = |name: &str| std::fs::read_to_string(binaries.join(name)).ok();
    let driver = source("driver.jar.source");
    driver.is_some() && driver == source("plan6.source")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_driver_from_the_same_sources_fits() {
        let dir = std::env::temp_dir().join(format!("unstuck-build-source-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let write = |name: &str, text: &str| std::fs::write(dir.join(name), text).unwrap();
        assert!(!fits(&dir), "both are of an older build");
        write("driver.jar.source", "one");
        assert!(!fits(&dir));
        write("plan6.source", "two");
        assert!(!fits(&dir));
        write("plan6.source", "one");
        assert!(fits(&dir));
        assert!(OTHER.contains("stage:sidecar"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
