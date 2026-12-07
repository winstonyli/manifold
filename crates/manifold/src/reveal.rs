//! Reveal-in-Explorer methods of `App`.

use super::*;
use crate::store::model::NodeId;

/// What a reveal shows: a file selected in its folder, or a folder alone.
#[derive(Debug, PartialEq)]
pub(crate) enum Shown {
    File(String),
    Folder(std::path::PathBuf),
}

impl App {
    /// Shows `shown` in the desktop's file manager.
    #[cfg(windows)]
    fn reveal_in_explorer(shown: &Shown) -> Result<(), String> {
        use std::os::windows::process::CommandExt;
        let arg = match shown {
            Shown::File(path) => explorer_select_arg(path),
            Shown::Folder(folder) => crate::text::explorer_folder_arg(&folder.to_string_lossy()),
        };
        // `raw_arg`, not `arg`: `arg` would escape the quotes the `explorer_*_arg` functions add.
        std::process::Command::new("explorer.exe")
            .raw_arg(arg)
            .spawn()
            .map(drop)
            .map_err(|e| format!("Couldn't open Explorer: {e}"))
    }
    /// Elsewhere there is no portable "select this file", so a file's containing folder is opened with the desktop's
    /// own handler (`xdg-open` on Linux, `open` on macOS).
    #[cfg(not(windows))]
    fn reveal_in_explorer(shown: &Shown) -> Result<(), String> {
        let opener = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
        let folder = match shown {
            Shown::File(path) => {
                std::path::Path::new(path).parent().ok_or_else(|| format!("{path} has no containing folder"))?
            }
            Shown::Folder(folder) => folder.as_path(),
        };
        std::process::Command::new(opener)
            .arg(folder)
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("Couldn't open {}: {opener}: {e}", folder.display()))
    }

    /// The real file behind a Download/Image/Pdf/Json node, in the form
    /// Explorer and a pasted clipboard path understand -- what both
    /// "Open Containing Folder" (`reveal_node`) and "Copy Path" use. A
    /// download's path is already in Windows terms (a WSL host's are mapped as
    /// they arrive, `process_manager::in_app_terms`), and an image/PDF/JSON path
    /// came from a Windows file picker, so both are used as-is.
    /// `None` for kinds with no backing file (Tab, Group, Note, Jar), and for an
    /// empty path: "no file" (a Download from a `Trust::Foreign` import has
    /// its machine-local path dropped).
    pub(crate) fn node_file_path(&self, id: NodeId) -> Option<String> {
        let path = match &self.nodes.get(&id)?.runtime {
            Runtime::Download(download) => Some(download.path.clone()),
            Runtime::Image(image) => Some(image.path.clone()),
            Runtime::Pdf(pdf) => Some(pdf.path.clone()),
            Runtime::Json(json) => Some(json.path().to_owned()),
            Runtime::Tab(_)
            | Runtime::Unloaded(_)
            | Runtime::Note(_)
            | Runtime::Jar
            | Runtime::Unknown
            | Runtime::None => None,
        };
        path.filter(|p| !p.is_empty())
    }

    /// What revealing node `id` shows: its file, selected in its folder, or for a failed download, whose file never
    /// landed, the folder it was meant for (the one its tooltip names, `download_failure`). `Err` is the toast for a
    /// file node with nothing to show; `None` for kinds with no file.
    pub(crate) fn reveal_target(&self, id: NodeId) -> Option<Result<Shown, String>> {
        let node = self.nodes.get(&id)?;
        if let Some(folder) = self.failed_download_folder(id) {
            return Some(match folder {
                Some(folder) if folder.is_dir() => Ok(Shown::Folder(folder)),
                Some(folder) => Err(format!("The download folder {} isn't there", folder.display())),
                None => Err("This download has no folder".to_string()),
            });
        }
        let has_file = matches!(node.runtime, Runtime::Download(_) | Runtime::Image(_) | Runtime::Pdf(_))
            || matches!(&node.runtime, Runtime::Json(p) if !p.is_inline());
        match self.node_file_path(id) {
            Some(path) => Some(Ok(Shown::File(path))),
            None if has_file => Some(Err("This file's path isn't known on this machine".to_string())),
            None => None,
        }
    }

    /// Opens a node's file's containing folder with the file pre-selected
    /// (a plain click on a download card does this too -- same "just show
    /// the obvious thing, no custom UI" posture as the download itself, see
    /// `ViewToHost::DownloadCompleted`'s doc comment), or what `reveal_target`
    /// shows instead. A failure is toasted.
    pub(crate) fn reveal_node(&mut self, id: NodeId) {
        match self.reveal_target(id) {
            Some(Ok(shown)) => {
                if let Err(e) = Self::reveal_in_explorer(&shown) {
                    self.queue_toast(e);
                }
            }
            Some(Err(e)) => self.queue_toast(e),
            None => {}
        }
    }
}
