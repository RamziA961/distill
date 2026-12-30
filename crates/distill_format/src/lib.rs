//! Lets distill open files that an older version of it saved.
//!
//! What distill saves changes over time: a value gets another name, or another unit. The files that
//! people already have must still open. Each kind of file therefore has a *format*, which is a
//! number written in the file. This crate reads a file in any of its formats, and brings it up to
//! date. `distill_core` uses it for objects, and `distill_settings` for the user's settings.
//!
//! # Changing what a file contains
//!
//! Here, a width was first saved in centimetres, and later in millimetres. A file with the first
//! format is read as if it had been saved with the second:
//!
//! ```
//! use std::io;
//!
//! use distill_format::Contents;
//! use serde::{Deserialize, de::DeserializeOwned};
//!
//! /// The first format has the width in centimetres.
//! #[derive(Deserialize)]
//! struct V1 {
//!     width_cm: f32,
//! }
//!
//! /// The second has it in millimetres.
//! #[derive(Deserialize)]
//! struct V2 {
//!     width_mm: f32,
//! }
//!
//! impl From<V1> for V2 {
//!     fn from(old: V1) -> Self {
//!         Self { width_mm: old.width_cm * 10.0 }
//!     }
//! }
//!
//! distill_format::formats! {
//!     type Newest;
//!     1 => V1,
//!     2 => V2,
//! }
//!
//! /// Says how to read these files, which are JSON.
//! struct Json(serde_json::Value);
//!
//! impl Contents for Json {
//!     type Error = io::Error;
//!
//!     fn number(&self) -> io::Result<u32> {
//!         Ok(u32::deserialize(&self.0["format"])?)
//!     }
//!
//!     fn parse<T: DeserializeOwned>(&self) -> io::Result<T> {
//!         Ok(T::deserialize(&self.0)?)
//!     }
//! }
//!
//! # fn main() -> io::Result<()> {
//! let old_file = serde_json::json!({ "format": 1, "width_cm": 2.5 });
//! let contents: Newest = distill_format::read(&Json(old_file))?;
//! assert_eq!(contents.width_mm, 25.0);
//! # Ok(())
//! # }
//! ```
//!
//! A format never changes once people have files in it, as those files would no longer be read
//! correctly. A change gets a new format instead, with a conversion from the one before. An old
//! file goes through all of them in turn. This only happens in memory: the file itself changes when
//! it is next saved.
//!
//! # When a new format is needed
//!
//! Only for a *breaking change*, which is one that an older version of distill would misread or
//! could not read: something is renamed or removed, or gets another meaning or unit. An addition
//! that can be left out does not need one.
//!
//! With the feature `check`, the module `check` has tests that notice if a format was changed by
//! mistake.

use std::io;

use serde::{Deserialize, de::DeserializeOwned};

#[cfg(any(test, feature = "check"))]
pub mod check;

/// What a file in one format contains. Do not implement this by hand: [`formats!`] does it for each
/// format in its list.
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

/// Lists the formats of one kind of file, from the first to the newest, which gets the name after
/// `type`:
///
/// ```ignore
/// distill_format::formats! {
///     type Newest;
///     1 => v1::Object,
///     2 => v2::Object,
/// }
/// ```
///
/// Each needs a conversion from the one before it, as a `From`. A list that leaves out a number
/// does not compile.
///
/// In tests, the function `descriptions` gives a [`check::Description`] of each. The crate needs
/// the feature `check` for that in its `dev-dependencies`, and the formats have to derive
/// `schemars::JsonSchema`.
#[macro_export]
macro_rules! formats {
    (@after $previous:ty, $newest:ident;) => {
        type $newest = $previous;
    };
    (@after $previous:ty, $newest:ident; $number:literal => $format:ty, $($rest:tt)*) => {
        impl $crate::Format for $format {
            const NUMBER: u32 = $number;
            type Previous = $previous;
        }

        $crate::formats!(@after $format, $newest; $($rest)*);
    };
    (@first $newest:ident; $number:literal => $first:ty, $($rest:tt)*) => {
        impl From<$crate::NoFormat> for $first {
            fn from(none: $crate::NoFormat) -> Self {
                match none {}
            }
        }

        $crate::formats!(@after $crate::NoFormat, $newest; $number => $first, $($rest)*);
    };
    (type $newest:ident; $($number:literal => $format:ty),+ $(,)?) => {
        $crate::formats!(@first $newest; $($number => $format,)+);

        /// What files in each format contain.
        #[cfg(test)]
        fn descriptions() -> Vec<$crate::check::Description> {
            vec![$($crate::check::Description::of::<$format>()),+]
        }
    };
}

/// For an optional field in a language that marks optional values, such as RON with `Some(1)`. This
/// writes and reads the value alone, as `1`.
///
/// Use [`bare::serialize`] as `serialize_with` and [`bare::deserialize`] as `deserialize_with`. The
/// field also needs `default`, and a `skip_serializing_if` that leaves it out if it has no value.
pub mod bare {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    /// Writes the value that `value` holds. Panics if there is none.
    pub fn serialize<T: Serialize, S: Serializer>(
        value: &Option<T>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        value
            .as_ref()
            .expect("left out when none")
            .serialize(serializer)
    }

    /// Reads a value.
    pub fn deserialize<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<T>, D::Error> {
        T::deserialize(deserializer).map(Some)
    }
}

/// A file that has been opened, but not yet read as a format. This says how to do so in the
/// language that the file is written in, such as JSON.
pub trait Contents {
    /// What goes wrong when a file cannot be read.
    type Error: From<UnknownFormat>;

    /// The number of the format that the file says it has.
    fn number(&self) -> Result<u32, Self::Error>;

    /// Reads the file as `T`, which is the type of the format that the file has.
    fn parse<T: DeserializeOwned>(&self) -> Result<T, Self::Error>;
}

/// Why a file has a format that this version of distill cannot read.
#[derive(Clone, Copy, Debug, PartialEq, thiserror::Error)]
pub enum UnknownFormat {
    /// A newer version of distill saved the file.
    #[error(
        "it was saved by a newer version of distill, so update distill to use it (it has format \
         {found}, and this version knows up to {newest})"
    )]
    Newer { found: u32, newest: u32 },
    /// No version has ever had this format, so the file is damaged.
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

/// Reads `contents`, whichever format they have, and brings them up to date.
///
/// The number is read before anything else. A newer file is therefore refused because of its
/// number, and not because of something in it that this version does not know.
pub fn read<T: Format, C: Contents>(contents: &C) -> Result<T, C::Error> {
    let number = contents.number()?;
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

    #[derive(Deserialize, schemars::JsonSchema)]
    struct Box1 {
        side: f32,
    }

    /// The side was renamed.
    #[derive(Deserialize, schemars::JsonSchema)]
    struct Box2 {
        width: f32,
    }

    impl From<Box1> for Box2 {
        fn from(old: Box1) -> Self {
            Self { width: old.side }
        }
    }

    /// The width is now in millimetres instead of centimetres.
    #[derive(Debug, Deserialize, PartialEq, schemars::JsonSchema)]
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

    formats! {
        type Newest;
        1 => Box1,
        2 => Box2,
        3 => Box3,
    }

    /// A number, and the rest of a file with that number.
    struct Json(u32, &'static str);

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

        fn number(&self) -> Result<u32, Error> {
            Ok(self.0)
        }

        fn parse<T: DeserializeOwned>(&self) -> Result<T, Error> {
            serde_json::from_str(self.1).map_err(|_| Error::Json)
        }
    }

    #[test]
    fn every_older_format_is_brought_up_to_date() {
        for (number, text, width) in [
            (1, r#"{"side": 2}"#, 20.0),
            (2, r#"{"width": 2}"#, 20.0),
            (3, r#"{"width": 2}"#, 2.0),
        ] {
            assert_eq!(read(&Json(number, text)), Ok(Box3 { width }), "{number}");
        }
    }

    #[test]
    fn unknown_formats_are_refused_before_the_contents_are_read() {
        let refused = |number| read::<Newest, _>(&Json(number, "not JSON")).unwrap_err();
        let newer = UnknownFormat::Newer {
            found: 4,
            newest: 3,
        };
        assert_eq!(refused(4), Error::Format(newer));
        assert_eq!(refused(0), Error::Format(UnknownFormat::None(0)));
        assert_eq!(refused(1), Error::Json);
    }

    #[test]
    fn every_format_has_a_description() {
        let numbers: Vec<_> = descriptions().iter().map(|d| d.number).collect();
        assert_eq!(numbers, [1, 2, 3]);
    }
}
