//! Serves the built `ui/dist` bundle under `browser://chrome/`. Pure path logic here;
//! the CEF scheme handler factory lives in `cef_app.rs`.

use std::path::{Path, PathBuf};

/// Maps a `browser://chrome/...` URL to a file inside `root`.
/// Returns `None` for other origins, path traversal and missing files.
pub fn resolve(root: &Path, url: &str) -> Option<PathBuf> {
    let rest = url.strip_prefix(crate::bridge::CHROME_ORIGIN)?;
    let path = rest.split(['?', '#']).next().unwrap_or_default();
    let path = match path {
        "" | "/" => "index.html",
        p => p.strip_prefix('/')?,
    };
    // Only plain names: no traversal, no absolute paths, no percent-escapes.
    let safe = path
        .split('/')
        .all(|part| !part.is_empty() && part != "." && part != ".." && !part.contains(['%', '\\']));
    if !safe {
        return None;
    }
    let file = root.join(path);
    file.is_file().then_some(file)
}

/// MIME type for the files Vite emits.
pub fn mime_type(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()) {
        Some("html") => "text/html",
        Some("js" | "mjs") => "text/javascript",
        Some("css") => "text/css",
        Some("json") => "application/json",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("ico") => "image/x-icon",
        Some("woff2") => "font/woff2",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn dist() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("browser-app-scheme-{}", std::process::id()));
        fs::create_dir_all(dir.join("assets")).unwrap();
        fs::write(dir.join("index.html"), "<!doctype html>").unwrap();
        fs::write(dir.join("assets/app.js"), "").unwrap();
        dir
    }

    #[test]
    fn root_serves_index() {
        let root = dist();
        assert_eq!(
            resolve(&root, "browser://chrome/"),
            Some(root.join("index.html"))
        );
        assert_eq!(
            resolve(&root, "browser://chrome"),
            Some(root.join("index.html"))
        );
    }

    #[test]
    fn assets_resolve_and_query_is_ignored() {
        let root = dist();
        assert_eq!(
            resolve(&root, "browser://chrome/assets/app.js?v=1#x"),
            Some(root.join("assets/app.js"))
        );
    }

    #[test]
    fn traversal_other_origins_and_missing_files_are_rejected() {
        let root = dist();
        assert_eq!(resolve(&root, "browser://chrome/../secret"), None);
        assert_eq!(resolve(&root, "browser://chrome/assets/../../secret"), None);
        assert_eq!(resolve(&root, "browser://chrome/%2e%2e/secret"), None);
        assert_eq!(resolve(&root, "browser://chrome//etc/passwd"), None);
        assert_eq!(resolve(&root, "browser://other/index.html"), None);
        assert_eq!(resolve(&root, "browser://chrome/missing.js"), None);
        assert_eq!(resolve(&root, "browser://chrome/assets"), None);
    }

    #[test]
    fn mime_types() {
        assert_eq!(mime_type(Path::new("index.html")), "text/html");
        assert_eq!(mime_type(Path::new("a.js")), "text/javascript");
        assert_eq!(mime_type(Path::new("a.css")), "text/css");
        assert_eq!(mime_type(Path::new("a.svg")), "image/svg+xml");
        assert_eq!(mime_type(Path::new("a.woff2")), "font/woff2");
        assert_eq!(mime_type(Path::new("a.bin")), "application/octet-stream");
    }
}
