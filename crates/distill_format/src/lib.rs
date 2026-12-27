//! Versions of the files that distill saves, and how old ones are brought up to date.
//!
//! Each kind of file has a format, which is a number written in the file. The number goes up
//! with a breaking change, which is one that an older version of distill would misread or could
//! not read: something is renamed or removed, or gets another meaning. It does not go up for an
//! addition that can be left out.
//!
//! `docs/architecture/FILE_FORMATS.md` has the steps to take for a breaking change.
//!
//! [`read`] brings files of every older format up to date, one format at a time. This only
//! happens in memory. The file itself changes when it is next saved.

use std::io;

use serde::{Deserialize, de::DeserializeOwned};

/// The contents of a file in one format.
pub trait Format: DeserializeOwned + From<Self::Previous> {
    /// The number of this format. The first is 1, and each is one more than the one before.
    const NUMBER: u32;
    /// The format before this one, or [`NoFormat`] for the first.
    type Previous: Format;
}

/// What comes before the first format. It has no values, so no file can contain it.
#[derive(Deserialize)]
pub enum NoFormat {}

impl Format for NoFormat {
    const NUMBER: u32 = 0;
    type Previous = Self;
}

/// Makes `$first` the first format of a file.
#[macro_export]
macro_rules! first_format {
    ($first:ty) => {
        impl $crate::Format for $first {
            const NUMBER: u32 = 1;
            type Previous = $crate::NoFormat;
        }

        impl From<$crate::NoFormat> for $first {
            fn from(none: $crate::NoFormat) -> Self {
                match none {}
            }
        }
    };
}

/// A file whose contents can be read as different types. How depends on the language that it is
/// written in, such as JSON.
pub trait Contents {
    type Error: From<UnknownFormat>;

    fn parse<T: DeserializeOwned>(&self) -> Result<T, Self::Error>;
}

/// The reasons a file's format cannot be read.
#[derive(Clone, Copy, Debug, PartialEq, thiserror::Error)]
pub enum UnknownFormat {
    #[error(
        "it was saved by a newer version of distill, so update distill to use it (it has format \
         {found}, and this version knows up to {newest})"
    )]
    Newer { found: u32, newest: u32 },
    #[error("there is no format {0}")]
    None(u32),
}

impl From<UnknownFormat> for io::Error {
    fn from(error: UnknownFormat) -> Self {
        let kind = match error {
            UnknownFormat::Newer { .. } => io::ErrorKind::Unsupported,
            UnknownFormat::None(_) => io::ErrorKind::InvalidData,
        };
        Self::new(kind, error)
    }
}

/// Reads `contents`, which are in the format `number`, and brings them up to date.
///
/// The caller reads the number from the file first. A newer file is therefore refused because of
/// its number, and not because of something in it that this version does not know.
pub fn read<T: Format, C: Contents>(number: u32, contents: &C) -> Result<T, C::Error> {
    if number > T::NUMBER {
        let newest = T::NUMBER;
        return Err(UnknownFormat::Newer {
            found: number,
            newest,
        }
        .into());
    }
    up_to_date(number, contents)
}

fn up_to_date<T: Format, C: Contents>(number: u32, contents: &C) -> Result<T, C::Error> {
    const {
        let is_next = T::NUMBER == <T::Previous as Format>::NUMBER + 1;
        assert!(T::NUMBER == 0 || is_next, "a format was left out");
    }
    if T::NUMBER == 0 {
        Err(UnknownFormat::None(number).into())
    } else if number == T::NUMBER {
        contents.parse()
    } else {
        up_to_date::<T::Previous, C>(number, contents).map(T::from)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Deserialize)]
    struct Box1 {
        side: f32,
    }
    first_format!(Box1);

    /// The side was renamed.
    #[derive(Deserialize)]
    struct Box2 {
        width: f32,
    }

    impl From<Box1> for Box2 {
        fn from(old: Box1) -> Self {
            Self { width: old.side }
        }
    }

    impl Format for Box2 {
        const NUMBER: u32 = 2;
        type Previous = Box1;
    }

    /// The width is now in millimetres instead of centimetres.
    #[derive(Debug, Deserialize, PartialEq)]
    struct Box3 {
        width: f32,
    }

    impl From<Box2> for Box3 {
        fn from(old: Box2) -> Self {
            Self {
                width: old.width * 10.0,
            }
        }
    }

    impl Format for Box3 {
        const NUMBER: u32 = 3;
        type Previous = Box2;
    }

    struct Json(&'static str);

    #[derive(Debug, PartialEq)]
    enum Error {
        Format(UnknownFormat),
        Json,
    }

    impl From<UnknownFormat> for Error {
        fn from(error: UnknownFormat) -> Self {
            Self::Format(error)
        }
    }

    impl Contents for Json {
        type Error = Error;

        fn parse<T: DeserializeOwned>(&self) -> Result<T, Error> {
            serde_json::from_str(self.0).map_err(|_| Error::Json)
        }
    }

    #[test]
    fn every_older_format_is_brought_up_to_date() {
        for (number, text, width) in [
            (1, r#"{"side": 2}"#, 20.0),
            (2, r#"{"width": 2}"#, 20.0),
            (3, r#"{"width": 2}"#, 2.0),
        ] {
            assert_eq!(read(number, &Json(text)), Ok(Box3 { width }), "{number}");
        }
    }

    #[test]
    fn unknown_formats_are_refused_before_the_contents_are_read() {
        let refused = |number| read::<Box3, _>(number, &Json("not JSON")).unwrap_err();
        let newer = UnknownFormat::Newer {
            found: 4,
            newest: 3,
        };
        assert_eq!(refused(4), Error::Format(newer));
        assert_eq!(refused(0), Error::Format(UnknownFormat::None(0)));
        assert_eq!(refused(1), Error::Json);
    }
}
