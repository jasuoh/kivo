//! The system's print dialog (#189). The portal gets the page as an open PDF file.

use std::fs::File;

use ashpd::WindowIdentifier;
use ashpd::desktop::print::{PrintOptions, PrintProxy};

/// Opens the dialog for `file`; done when the user printed or cancelled. `parent` is the X11 window
/// it belongs to, `title` names the print job.
pub async fn print(parent: Option<u32>, title: &str, file: &File) -> ashpd::Result<()> {
    let parent = parent.map(|id| WindowIdentifier::from_xid(id.into()));
    let answer = PrintProxy::new()
        .await?
        .print(
            parent.as_ref(),
            title,
            file,
            PrintOptions::default().set_modal(true),
        )
        .await?
        .response();
    match answer {
        Err(ashpd::Error::Response(_)) => Ok(()),
        answer => answer,
    }
}
