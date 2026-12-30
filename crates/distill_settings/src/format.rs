//! How the settings are written, which is as JSON. Only this module and the formats in it know
//! that there are versions. Everything else reads and changes [`Settings`].
//!
//! Each format is a module with everything that a file in it contains, as plain data without
//! defaults or checks. It describes files that exist, so it must not change.
//! A breaking change needs a new format. The docs of `distill_format` say which changes are.

use std::io;

use distill_format::{Contents, Format};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Map, Value, json};

use super::{Agents, Grid, Settings};

#[cfg(test)]
mod tests;
mod v1;

distill_format::formats! {
    type Newest;
    1 => v1::Settings,
}

/// The name of the format's number in the file.
const FORMAT: &str = "format";

/// The settings as they are written.
struct Json<'a>(&'a Value);

impl Contents for Json<'_> {
    type Error = io::Error;

    fn number(&self) -> io::Result<u32> {
        // Someone who writes the file by hand may leave out the number.
        match self.0.get(FORMAT) {
            Some(number) => Ok(u32::deserialize(number)?),
            None => Ok(1),
        }
    }

    fn parse<T: DeserializeOwned>(&self) -> io::Result<T> {
        Ok(T::deserialize(self.0)?)
    }
}

/// All that is stored, in the newest format. This can be more than this version of
/// distill knows, as a newer one may have added to it.
pub struct Stored(Value);

impl Default for Stored {
    fn default() -> Self {
        Self(json!({ FORMAT: Newest::NUMBER }))
    }
}

impl Stored {
    /// Reads `text`, whichever version of distill wrote it. Without a text, nothing is stored yet,
    /// so all settings are the defaults.
    pub fn read(text: Option<&[u8]>) -> io::Result<Self> {
        let Some(text) = text else {
            return Ok(Self::default());
        };
        let stored: Map<String, Value> = serde_json::from_slice(text)?;
        let stored = Value::Object(stored);
        let settings: Newest = distill_format::read(&Json(&stored))?;
        let mut stored = match Json(&stored).number()? == Newest::NUMBER {
            true => stored,
            false => serde_json::to_value(settings)?,
        };
        stored[FORMAT] = Newest::NUMBER.into();
        Ok(Self(stored))
    }

    /// The settings. Those that are not stored are the defaults.
    pub fn settings(&self) -> io::Result<Settings> {
        Ok(Json(&self.0).parse::<Newest>()?.into())
    }

    /// Reads `text`, and changes what differs between `before` and `after`. Everything else in it
    /// stays as it is: another window may have changed it, or a newer version of distill may have
    /// added it. A damaged text is replaced, but one that a newer version of distill has written in
    /// another format is not.
    pub fn changed(text: Option<&[u8]>, before: &Settings, after: &Settings) -> io::Result<Self> {
        match Self::read(text) {
            Ok(mut stored) => {
                copy_changes(&value(before), &value(after), &mut stored.0);
                Ok(stored)
            }
            Err(error) if is_damaged(&error) => Ok(Self::from(after)),
            Err(error) => Err(error),
        }
    }

    /// The text to store.
    pub fn text(&self) -> io::Result<Vec<u8>> {
        Ok(serde_json::to_vec_pretty(&self.0)?)
    }
}

impl From<&Settings> for Stored {
    fn from(settings: &Settings) -> Self {
        let mut stored = Self(value(settings));
        stored.0[FORMAT] = Newest::NUMBER.into();
        stored
    }
}

/// Whether a text does not have settings in it, as opposed to ones in a newer format.
fn is_damaged(error: &io::Error) -> bool {
    use io::ErrorKind::{InvalidData, UnexpectedEof};
    matches!(error.kind(), InvalidData | UnexpectedEof)
}

/// All of the `settings` as they are written, with those that are the defaults.
fn value(settings: &Settings) -> Value {
    // This is plain data, which JSON can always write.
    serde_json::to_value(Newest::from(settings)).expect("settings serialize")
}

/// Sets what differs between `before` and `after` in `stored`, also inside of groups.
fn copy_changes(before: &Value, after: &Value, stored: &mut Value) {
    if before == after {
        return;
    }
    let (Value::Object(old), Value::Object(new)) = (before, after) else {
        *stored = after.clone();
        return;
    };
    if !stored.is_object() {
        *stored = json!({});
    }
    for (name, value) in new {
        let old = old.get(name).unwrap_or(&Value::Null);
        if old != value {
            copy_changes(old, value, &mut stored[name]);
        }
    }
}

impl From<&Settings> for v1::Settings {
    fn from(Settings { grid, agents }: &Settings) -> Self {
        Self {
            grid: Some(v1::Grid {
                detail: Some(grid.detail),
            }),
            agents: Some(v1::Agents {
                enabled: Some(agents.enabled),
                max_windows: Some(agents.max_windows),
            }),
        }
    }
}

impl From<v1::Settings> for Settings {
    fn from(stored: v1::Settings) -> Self {
        let mut settings = Self::default();
        if let Some(v1::Grid { detail }) = stored.grid {
            let [least, .., most] = Grid::DETAILS;
            let detail = detail.unwrap_or(settings.grid.detail);
            // Someone may have written another number by hand.
            settings.grid.detail = detail.clamp(least, most);
        }
        if let Some(v1::Agents {
            enabled,
            max_windows,
        }) = stored.agents
        {
            let Agents {
                enabled: default_enabled,
                max_windows: default_max_windows,
            } = settings.agents;
            settings.agents = Agents {
                enabled: enabled.unwrap_or(default_enabled),
                max_windows: max_windows.unwrap_or(default_max_windows),
            };
        }
        settings
    }
}
