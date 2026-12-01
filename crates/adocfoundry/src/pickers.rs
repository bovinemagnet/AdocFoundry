//! The system's file and folder pickers, whose answers every caller reads alike: a picker
//! that cannot open says why rather than doing nothing (#824). On Linux the picker is
//! xdg-desktop-portal's file chooser, which a desktop may not have.

use std::fmt::Display;
use std::path::{Path, PathBuf};

use gpui::{App, AsyncWindowContext, Window};
use gpui_component::{notification::Notification, WindowExt as _};

/// What a picker gave.
#[derive(Debug, PartialEq)]
pub(crate) enum Picked<T> {
    Chosen(T),
    /// Closed without a choice.
    Cancelled,
    /// The picker could not open, or gave nothing usable; the message says why.
    Failed(String),
}

/// What `prompt_for_paths` gave: never an empty list as a choice, since a chooser gives only
/// the local files of what was chosen.
pub(crate) fn paths<E: Display, C>(
    answer: Result<Result<Option<Vec<PathBuf>>, E>, C>,
) -> Picked<Vec<PathBuf>> {
    match path(answer) {
        Picked::Chosen(paths) if paths.is_empty() => Picked::Failed(NOT_LOCAL.to_owned()),
        picked => picked,
    }
}

/// What `prompt_for_new_path` gave, or any picker of one answer.
pub(crate) fn path<T, E: Display, C>(answer: Result<Result<Option<T>, E>, C>) -> Picked<T> {
    match answer {
        Ok(Ok(Some(chosen))) => Picked::Chosen(chosen),
        // A picker gone without answering was closed with the window.
        Ok(Ok(None)) | Err(_) => Picked::Cancelled,
        Ok(Err(error)) => Picked::Failed(failure(&error, cfg!(target_os = "linux"))),
    }
}

const NOT_LOCAL: &str = "What was chosen is not on this computer's file system.";

/// Says why the picker could not open, and on Linux where the picker comes from.
fn failure(error: &dyn Display, linux: bool) -> String {
    let mut message = format!("The system's file chooser could not open: {error:#}");
    if linux {
        message.push_str(
            "\n\nOn Linux it comes from xdg-desktop-portal: install the portal with a backend \
             that has a file chooser, such as xdg-desktop-portal-gtk, xdg-desktop-portal-gnome \
             or xdg-desktop-portal-kde, then try again.",
        );
    }
    message
}

/// What was chosen, telling the user when the picker could not open; `None` unless something
/// was chosen.
pub(crate) fn chosen<T>(picked: Picked<T>, cx: &mut AsyncWindowContext) -> Option<T> {
    match picked {
        Picked::Chosen(chosen) => Some(chosen),
        Picked::Cancelled => None,
        Picked::Failed(problem) => {
            cx.update(|window, cx| report(problem, window, cx)).ok();
            None
        }
    }
}

fn report(message: String, window: &mut Window, cx: &mut App) {
    window.push_notification(Notification::error(message).autohide(false), cx);
}

/// The path typed in place of a picker's choice: `~` is the home folder. `None` for nothing
/// typed.
pub(crate) fn typed_path(text: &str, home: Option<&Path>) -> Option<PathBuf> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let path = match (text, home) {
        ("~", Some(home)) => home.to_path_buf(),
        (text, Some(home)) if text.starts_with("~/") => home.join(&text[2..]),
        (text, _) => PathBuf::from(text),
    };
    Some(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    type Answer<T> = Result<Result<Option<T>, String>, ()>;

    #[test]
    fn a_choice_is_chosen_and_a_closed_picker_cancelled() {
        let chosen: Answer<Vec<PathBuf>> = Ok(Ok(Some(vec![PathBuf::from("/docs")])));
        assert_eq!(paths(chosen), Picked::Chosen(vec![PathBuf::from("/docs")]));
        let closed: Answer<Vec<PathBuf>> = Ok(Ok(None));
        assert_eq!(paths(closed), Picked::Cancelled);
        let gone: Answer<Vec<PathBuf>> = Err(());
        assert_eq!(paths(gone), Picked::Cancelled);
        let new: Answer<PathBuf> = Ok(Ok(Some(PathBuf::from("/out.pdf"))));
        assert_eq!(path(new), Picked::Chosen(PathBuf::from("/out.pdf")));
    }

    /// #824: a picker that could not open said nothing at all.
    #[test]
    fn a_picker_that_cannot_open_says_why() {
        let failed: Answer<Vec<PathBuf>> = Ok(Err(
            "Couldn't open file picker due to missing xdg-desktop-portal implementation.".into(),
        ));
        let Picked::Failed(message) = paths(failed) else {
            panic!("a failure");
        };
        assert!(message.contains("missing xdg-desktop-portal implementation"));
        let failed: Answer<PathBuf> = Ok(Err("no portal".into()));
        assert!(matches!(path(failed), Picked::Failed(message) if message.contains("no portal")));
    }

    #[test]
    fn only_linux_is_told_about_the_portal() {
        let linux = failure(&"no portal", true);
        assert!(linux.starts_with("The system's file chooser could not open: no portal"));
        assert!(linux.contains("xdg-desktop-portal-gtk"));
        assert!(!failure(&"refused", false).contains("portal"));
    }

    /// A chooser that gives back only a location outside the file system gives no path.
    #[test]
    fn nothing_local_chosen_is_a_failure() {
        let remote: Answer<Vec<PathBuf>> = Ok(Ok(Some(Vec::new())));
        assert_eq!(paths(remote), Picked::Failed(NOT_LOCAL.to_owned()));
    }

    #[test]
    fn a_typed_path_starts_from_home_at_a_tilde() {
        let home = Path::new("/home/writer");
        assert_eq!(typed_path("  ", Some(home)), None);
        assert_eq!(typed_path("~", Some(home)), Some(home.to_path_buf()));
        assert_eq!(
            typed_path(" ~/docs/manual ", Some(home)),
            Some(home.join("docs/manual"))
        );
        assert_eq!(typed_path("~/docs", None), Some(PathBuf::from("~/docs")));
        assert_eq!(
            typed_path("~other", Some(home)),
            Some(PathBuf::from("~other"))
        );
        assert_eq!(
            typed_path("/srv/docs", Some(home)),
            Some(PathBuf::from("/srv/docs"))
        );
    }
}
