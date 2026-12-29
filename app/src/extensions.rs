//! Reads what an unpacked extension's `manifest.json` says about it (#94), for the settings and to
//! decide what loads. The folder is the user's; its texts are only ever shown as plain text.

use std::io::Read as _;
use std::path::Path;

use serde_json::Value;
use suvo_model::{ExtensionInfo, PageAccess, State};
use suvo_webview::policy::plain_text;

/// Longest manifest read, in bytes.
const MANIFEST_MAX: u64 = 1024 * 1024;
/// Longest name, version or host shown, in characters.
const TEXT_MAX: usize = 100;

/// Permissions to change what Suvo sets for privacy (`crates/hardening`): Chromium puts an
/// extension's value above ours. No DevTools extension needs them.
const OVERRIDES: [&str; 3] = ["privacy", "proxy", "contentSettings"];
/// Permissions that show any page without naming one.
const SEES_PAGES: [&str; 4] = ["debugger", "desktopCapture", "pageCapture", "tabCapture"];

/// What the extension in `folder` says about itself, or why it cannot be added.
pub fn read(folder: &Path) -> Result<ExtensionInfo, String> {
    let mut text = String::new();
    std::fs::File::open(folder.join("manifest.json"))
        .map_err(|_| {
            let name = folder.file_name().unwrap_or_default().to_string_lossy();
            let name = plain_text(&name, TEXT_MAX);
            format!("\"{name}\" has no manifest.json: it is not an extension's folder.")
        })?
        .take(MANIFEST_MAX)
        .read_to_string(&mut text)
        .map_err(|e| format!("The extension's manifest.json cannot be read: {e}."))?;
    let manifest: Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|e| format!("The extension's manifest.json is not valid: {e}."))?;
    if manifest["manifest_version"] != 3 {
        return Err("Chromium loads only extensions with manifest version 3.".into());
    }
    // Chromium refuses it then. Most likely this is the source folder, not the built one.
    if let Some(file) = files(&manifest).find(|f| !folder.join(f).is_file()) {
        let file = plain_text(file, TEXT_MAX);
        return Err(format!(
            "The extension is not complete: {file} is missing. Choose its built folder."
        ));
    }
    let asked = permissions(&manifest);
    if let Some(name) = asked.iter().find(|p| OVERRIDES.contains(&p.as_str())) {
        return Err(format!(
            "The extension wants to change Suvo's own privacy settings (\"{name}\")."
        ));
    }
    let word = |key: &str| plain_text(manifest[key].as_str().unwrap_or(""), TEXT_MAX);
    let name = Some(word("name"))
        // A translated name (`__MSG_…__`) stands in another file: the folder's name will do.
        .filter(|name| !name.is_empty() && !name.starts_with("__MSG_"))
        .or_else(|| Some(plain_text(&folder.file_name()?.to_string_lossy(), TEXT_MAX)))
        .unwrap_or_default();
    Ok(ExtensionInfo {
        name,
        version: word("version"),
        access: access(&manifest),
    })
}

/// The files the manifest names that Chromium needs to load it.
fn files(manifest: &Value) -> impl Iterator<Item = &str> {
    let scripts = manifest["content_scripts"].as_array().into_iter().flatten();
    scripts
        .flat_map(|script| [&script["js"], &script["css"]])
        .filter_map(Value::as_array)
        .flatten()
        .chain([
            &manifest["background"]["service_worker"],
            &manifest["devtools_page"],
        ])
        .filter_map(Value::as_str)
        // A leading slash means the extension's folder.
        .map(|file| file.trim_start_matches('/'))
}

fn strings(list: &Value) -> Vec<String> {
    let list = list.as_array().into_iter().flatten();
    list.filter_map(|v| v.as_str().map(str::to_owned)).collect()
}

/// What the extension may use, now or after asking.
fn permissions(manifest: &Value) -> Vec<String> {
    let mut list = strings(&manifest["permissions"]);
    list.extend(strings(&manifest["optional_permissions"]));
    list
}

/// The pages the extension may read and change, now or after asking.
fn access(manifest: &Value) -> PageAccess {
    // A panel in DevTools runs scripts in whatever page DevTools is open for.
    let sees_pages = |p: &String| SEES_PAGES.contains(&p.as_str());
    if manifest["devtools_page"].is_string() || permissions(manifest).iter().any(sees_pages) {
        return PageAccess::Every;
    }
    let mut patterns = strings(&manifest["host_permissions"]);
    patterns.extend(strings(&manifest["optional_host_permissions"]));
    for script in manifest["content_scripts"].as_array().into_iter().flatten() {
        patterns.extend(strings(&script["matches"]));
    }
    let mut hosts = Vec::new();
    for pattern in patterns {
        if pattern == "<all_urls>" {
            return PageAccess::Every;
        }
        let Some((scheme, rest)) = pattern.split_once("://") else {
            continue;
        };
        // No page of ours has such an address.
        if scheme == "file" {
            continue;
        }
        let host = rest.split('/').next().unwrap_or("");
        if host == "*" || host.starts_with("*:") {
            return PageAccess::Every;
        }
        let host = plain_text(host, TEXT_MAX);
        if !host.is_empty() && !hosts.contains(&host) {
            hosts.push(host);
        }
    }
    PageAccess::Only(hosts)
}

/// Before CEF starts: reads every manifest again and returns the folders this start loads.
pub fn start(state: &mut State) -> Vec<std::path::PathBuf> {
    for extension in &mut state.extensions {
        extension.info = read(Path::new(&extension.folder))
            .inspect_err(|e| eprintln!("app: extension {} not loaded: {e}", extension.folder))
            .ok();
    }
    let folders = state.start_extensions();
    folders.into_iter().map(Into::into).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use suvo_model::Command;

    struct Folder(std::path::PathBuf);

    impl Folder {
        fn new(name: &str, manifest: &str) -> Self {
            let dir = format!("suvo-extension-{}-{name}", std::process::id());
            let dir = std::env::temp_dir().join(dir);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("manifest.json"), manifest).unwrap();
            Self(dir)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn access_of(json: &str) -> PageAccess {
        access(&serde_json::from_str(json).unwrap())
    }

    fn only(hosts: &[&str]) -> PageAccess {
        PageAccess::Only(hosts.iter().map(|h| h.to_string()).collect())
    }

    #[test]
    fn name_and_version_are_plain_text() {
        let folder = Folder::new(
            "name",
            "\u{feff}{\"manifest_version\":3,\"name\":\"Re\u{202e}act\\n Tools\",\"version\":\"8.0.1\"}",
        );
        let info = read(&folder.0).unwrap();
        assert_eq!(info.name, "React Tools");
        assert_eq!(info.version, "8.0.1");
        assert_eq!(info.access, only(&[]));
    }

    #[test]
    fn a_translated_or_missing_name_is_the_folders() {
        for (name, manifest) in [
            ("msg", r#"{"manifest_version":3,"name":"__MSG_appName__"}"#),
            ("none", r#"{"manifest_version":3}"#),
        ] {
            let folder = Folder::new(name, manifest);
            let info = read(&folder.0).unwrap();
            assert_eq!(folder.0.file_name().unwrap().to_str().unwrap(), info.name);
        }
    }

    #[test]
    fn a_folder_without_a_usable_manifest_is_refused() {
        let refused = |path: &Path| read(path).unwrap_err();
        assert!(refused(Path::new("/x/nothing")).contains("\"nothing\" has no manifest.json"));
        let broken = Folder::new("broken", "{");
        assert!(refused(&broken.0).contains("not valid"));
        let old = Folder::new("old", r#"{"manifest_version":2,"name":"Old"}"#);
        assert!(refused(&old.0).contains("version 3"));
        let source = Folder::new(
            "source",
            r#"{"manifest_version":3,"background":{"service_worker":"/manifest.json"},
                "content_scripts":[{"js":["dist/hook.js"]}]}"#,
        );
        assert!(refused(&source.0).contains("dist/hook.js is missing"));
    }

    #[test]
    fn an_extension_that_overrides_the_privacy_settings_is_refused() {
        for (name, key) in [
            ("privacy", "permissions"),
            ("proxy", "optional_permissions"),
            ("contentSettings", "permissions"),
        ] {
            let manifest = format!(r#"{{"manifest_version":3,"{key}":["storage","{name}"]}}"#);
            let folder = Folder::new(name, &manifest);
            assert!(read(&folder.0).unwrap_err().contains(name));
        }
    }

    #[test]
    fn access_names_the_hosts_or_every_page() {
        for every in [
            r#"{"host_permissions":["<all_urls>"]}"#,
            r#"{"host_permissions":["https://a.example/*","*://*/*"]}"#,
            r#"{"optional_host_permissions":["https://*/*"]}"#,
            r#"{"host_permissions":["http://*:8080/*"]}"#,
            r#"{"content_scripts":[{"js":["a.js"]},{"matches":["http://*/app/*"]}]}"#,
            r#"{"permissions":["storage","debugger"]}"#,
            r#"{"optional_permissions":["tabCapture"]}"#,
            r#"{"devtools_page":"devtools.html"}"#,
        ] {
            assert_eq!(access_of(every), PageAccess::Every, "{every}");
        }
        assert_eq!(
            access_of(
                r#"{"host_permissions":["https://a.example/*","file:///*"],
                    "content_scripts":[{"matches":["*://*.b.example/x","http://a.example/*"]}]}"#
            ),
            only(&["a.example", "*.b.example"])
        );
        assert_eq!(access_of(r#"{"permissions":["storage"]}"#), only(&[]));
        assert_eq!(access_of(r#"{"host_permissions":7}"#), only(&[]));
    }

    #[test]
    fn every_start_reads_the_folder_again() {
        let folder = Folder::new("start", r#"{"manifest_version":3,"name":"One"}"#);
        let path = folder.0.to_str().unwrap().to_owned();
        let mut state = State {
            developer_mode: true,
            ..State::default()
        };
        let info = read(&folder.0).unwrap();
        let add = Command::AddExtension { folder: path, info };
        state.apply(add).unwrap();
        std::fs::write(
            folder.0.join("manifest.json"),
            r#"{"manifest_version":3,"name":"Two","host_permissions":["<all_urls>"]}"#,
        )
        .unwrap();
        assert_eq!(start(&mut state), std::slice::from_ref(&folder.0));
        let info = state.extensions[0].info.as_ref().unwrap();
        assert_eq!(
            (info.name.as_str(), &info.access),
            ("Two", &PageAccess::Every)
        );

        std::fs::remove_file(folder.0.join("manifest.json")).unwrap();
        assert!(start(&mut state).is_empty());
        assert!(state.extensions[0].info.is_none() && !state.extensions[0].loaded);
    }
}
