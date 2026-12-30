//! What every place that keeps the settings has in common.

use std::io;

use crate::{Settings, format::Stored};

/// Makes the new text from the one that is stored, if there is one.
pub type Change<'a> = dyn Fn(Option<&[u8]>) -> io::Result<Vec<u8>> + 'a;

/// Somewhere to keep the settings. A place only stores a text. What is in it, and what happens if
/// it is damaged or from a newer version of distill, is the same for all of them.
pub trait SettingsPlace: Send + Sync {
    /// The text that is stored, or `None` before the settings are first written.
    fn text(&self) -> io::Result<Option<Vec<u8>>>;

    /// Replaces the text with what `change` makes of it, and returns the new one. Nobody else can
    /// write in between, so that two windows do not undo what the other saves. If `change` fails,
    /// everything stays as it is.
    fn replace(&self, change: &Change) -> io::Result<Vec<u8>>;

    /// The settings, which are the defaults until they are first written.
    fn read(&self) -> io::Result<Settings> {
        Stored::read(self.text()?.as_deref())?.settings()
    }

    /// Saves what differs between `before` and `after`, and returns the settings as they are
    /// then. Everything else that is stored stays as it is: another window may have changed it, or
    /// a newer version of distill may have added it. A damaged text is replaced, but one that a
    /// newer version of distill has written in another format is not.
    fn change(&self, before: &Settings, after: &Settings) -> io::Result<Settings> {
        let text = self.replace(&|text| Stored::changed(text, before, after)?.text())?;
        Stored::read(Some(&text))?.settings()
    }
}

#[cfg(test)]
mod tests;
