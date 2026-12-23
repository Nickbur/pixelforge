//! The system's own file dialogs.

use crate::picture::decode;
use gpui_kit::Window;
use std::cell::RefCell;
use std::path::PathBuf;

/// What a dialog asks for.
pub(super) struct Question<'a> {
    pub title: &'a str,
    /// A name for the kinds of files, and their extensions.
    pub kinds: (&'a str, &'a [&'a str]),
}

impl Question<'_> {
    pub fn picture(title: &str) -> Question<'_> {
        Question {
            title,
            kinds: ("Pictures", &decode::EXTENSIONS),
        }
    }

    fn dialog(&self, window: &Window) -> rfd::AsyncFileDialog {
        let (name, extensions) = self.kinds;
        rfd::AsyncFileDialog::new()
            .set_title(self.title)
            .add_filter(name, extensions)
            .set_parent(window)
    }
}

thread_local! {
    static ANSWER: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

/// What the next dialog of a test returns: tests have no screen to show one
/// on. Without an answer the dialog counts as cancelled.
#[cfg(test)]
pub(super) fn answer(path: PathBuf) {
    ANSWER.set(Some(path));
}

/// Ask for a file to open.
pub(super) fn ask_for_file(
    question: Question,
    window: &Window,
) -> impl Future<Output = Option<PathBuf>> + use<> {
    let shown = (!cfg!(test)).then(|| {
        let dialog = question.dialog(window);
        dialog.add_filter("All files", &["*"]).pick_file()
    });
    async move {
        match shown {
            Some(dialog) => dialog.await.map(|file| file.path().to_path_buf()),
            None => ANSWER.take(),
        }
    }
}

/// Ask where to save; `name` is the file name it starts with.
pub(super) fn ask_for_place(
    question: Question,
    folder: Option<PathBuf>,
    name: &str,
    window: &Window,
) -> impl Future<Output = Option<PathBuf>> + use<> {
    let shown = (!cfg!(test)).then(|| {
        let mut dialog = question.dialog(window).set_file_name(name);
        if let Some(folder) = folder {
            dialog = dialog.set_directory(folder);
        }
        dialog.save_file()
    });
    async move {
        match shown {
            Some(dialog) => dialog.await.map(|file| file.path().to_path_buf()),
            None => ANSWER.take(),
        }
    }
}

/// `path` with `ending`. A name typed with another ending keeps it and gets
/// this one after it: put in its place, "photo.jpg" asked for a mask would
/// write over "photo.png" without a question.
pub(super) fn ending_in(path: PathBuf, ending: &str) -> PathBuf {
    let right = path
        .extension()
        .is_some_and(|end| end.eq_ignore_ascii_case(ending));
    if right {
        return path;
    }
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{ending}"));
    path.with_file_name(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_with_another_ending_keeps_it() {
        let ending = |path: &str| ending_in(PathBuf::from(path), "png");
        assert_eq!(ending("/a/mask.png"), PathBuf::from("/a/mask.png"));
        assert_eq!(ending("/a/mask.PNG"), PathBuf::from("/a/mask.PNG"));
        assert_eq!(ending("/a/mask"), PathBuf::from("/a/mask.png"));
        assert_eq!(ending("/a/photo.jpg"), PathBuf::from("/a/photo.jpg.png"));
    }
}
