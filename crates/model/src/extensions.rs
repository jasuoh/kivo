//! The unpacked extensions the user added in Developer mode (#94, decision 0004).

use std::collections::HashSet;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::apply::ModelError;
use crate::types::State;

/// An extension the user added. Only the folder is saved: the rest is read again at every start,
/// because the folder is the user's and changes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Extension {
    /// Absolute path of the unpacked extension.
    pub folder: String,
    /// `None`: the manifest cannot be read, so the extension does not load.
    #[serde(skip)]
    pub info: Option<ExtensionInfo>,
    /// This run of the browser started with it.
    #[serde(skip)]
    pub loaded: bool,
}

/// What an extension's manifest says. Text from a file: shown as plain text only.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExtensionInfo {
    pub name: String,
    pub version: String,
    /// The pages it can read and change.
    pub access: PageAccess,
}

/// The pages an extension can read and change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PageAccess {
    Every,
    /// Match patterns or hosts; empty for none.
    Only(Vec<String>),
}

impl Default for PageAccess {
    fn default() -> Self {
        Self::Only(Vec::new())
    }
}

/// Chromium splits its list of folders at commas and takes no relative one.
fn loadable(folder: &str) -> bool {
    Path::new(folder).is_absolute() && !folder.contains(',')
}

impl State {
    /// The folders to start with; marks them as loaded. Call once, before the engine starts.
    pub fn start_extensions(&mut self) -> Vec<String> {
        for extension in &mut self.extensions {
            extension.loaded = self.developer_mode && extension.info.is_some();
        }
        let loaded = self.extensions.iter().filter(|e| e.loaded);
        loaded.map(|e| e.folder.clone()).collect()
    }

    /// Whether the next start loads other extensions than this one did.
    pub fn extensions_need_restart(&self) -> bool {
        self.extension_removed
            || self
                .extensions
                .iter()
                .any(|e| e.loaded != (self.developer_mode && e.info.is_some()))
    }

    pub(crate) fn add_extension(
        &mut self,
        folder: String,
        info: ExtensionInfo,
    ) -> Result<(), ModelError> {
        if !loadable(&folder) {
            return Err(ModelError::ExtensionFolder);
        }
        if self.extensions.iter().any(|e| e.folder == folder) {
            return Err(ModelError::ExtensionKnown);
        }
        self.extensions.push(Extension {
            folder,
            info: Some(info),
            loaded: false,
        });
        Ok(())
    }

    pub(crate) fn remove_extension(&mut self, folder: &str) {
        self.extension_removed |= self
            .extensions
            .iter()
            .any(|e| e.folder == folder && e.loaded);
        self.extensions.retain(|e| e.folder != folder);
    }

    /// Restored from a file: drops folders Chromium cannot load and repeated ones.
    pub(crate) fn sanitize_extensions(&mut self) {
        let mut seen = HashSet::new();
        self.extensions
            .retain(|e| loadable(&e.folder) && seen.insert(e.folder.clone()));
    }
}
