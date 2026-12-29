//! The system's file dialog for uploads (#141, #145). The portal is asked directly: GPUI's prompt
//! for paths has no file types.

use std::path::PathBuf;

use ashpd::WindowIdentifier;
use ashpd::desktop::file_chooser::{FileFilter, SelectedFiles};
use suvo_webview::AcceptedTypes;

/// What the dialog offers.
pub struct Request {
    /// The X11 window the dialog belongs to.
    pub parent: Option<u32>,
    pub label: String,
    pub multiple: bool,
    pub accept: AcceptedTypes,
}

/// Opens the dialog; `None` if the user cancelled it.
pub async fn choose(request: Request) -> ashpd::Result<Option<Vec<PathBuf>>> {
    let parent = request
        .parent
        .map(|id| WindowIdentifier::from_xid(id.into()));
    let answer = SelectedFiles::open_file()
        .identifier(parent)
        .modal(true)
        .title("Open File")
        .accept_label(request.label.as_str())
        .multiple(request.multiple)
        .filters(filters(&request.accept))
        .send()
        .await?
        .response();
    match answer {
        Ok(files) => Ok(Some(
            files
                .uris()
                .iter()
                .filter_map(|uri| url::Url::parse(uri.as_str()).ok()?.to_file_path().ok())
                .collect(),
        )),
        Err(ashpd::Error::Response(_)) => Ok(None),
        Err(error) => Err(error),
    }
}

/// Asks for the folder of an extension (#94); `None` if the user cancelled.
pub async fn choose_folder(parent: Option<u32>) -> ashpd::Result<Option<PathBuf>> {
    let answer = SelectedFiles::open_file()
        .identifier(parent.map(|id| WindowIdentifier::from_xid(id.into())))
        .modal(true)
        .title("Add Extension")
        .accept_label("Add")
        .directory(true)
        .send()
        .await?
        .response();
    match answer {
        Ok(files) => Ok(files
            .uris()
            .first()
            .and_then(|uri| url::Url::parse(uri.as_str()).ok()?.to_file_path().ok())),
        Err(ashpd::Error::Response(_)) => Ok(None),
        Err(error) => Err(error),
    }
}

/// The types the page takes, which the dialog shows first, and all files. None at all if the page
/// takes everything.
fn filters(accept: &AcceptedTypes) -> Vec<FileFilter> {
    if accept.mime_types.is_empty() && accept.extensions.is_empty() {
        return Vec::new();
    }
    let mut asked = FileFilter::new("Files this page takes");
    for kind in &accept.mime_types {
        asked = asked.mimetype(kind);
    }
    for extension in &accept.extensions {
        asked = asked.glob(&glob(extension));
    }
    vec![asked, FileFilter::new("All files").glob("*")]
}

/// `*.[pP][nN][gG]` for `png`: the dialogs tell capitals apart.
fn glob(extension: &str) -> String {
    let letters = extension.chars().map(|c| {
        if c.is_ascii_alphabetic() {
            format!("[{}{}]", c.to_ascii_lowercase(), c.to_ascii_uppercase())
        } else {
            c.to_string()
        }
    });
    format!("*.{}", letters.collect::<String>())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_dialog_offers_the_page_s_types_and_all_files() {
        assert!(filters(&AcceptedTypes::default()).is_empty());
        let accept = AcceptedTypes {
            mime_types: vec!["image/*".into()],
            extensions: vec!["tar.7z".into()],
        };
        let expected = [
            FileFilter::new("Files this page takes")
                .mimetype("image/*")
                .glob("*.[tT][aA][rR].7[zZ]"),
            FileFilter::new("All files").glob("*"),
        ];
        let debug = |filters: &[FileFilter]| format!("{filters:?}");
        assert_eq!(debug(&filters(&accept)), debug(&expected));
    }
}
