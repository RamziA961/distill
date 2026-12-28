//! Catches changes to formats that files already have, for the tests of crates that save files.
//!
//! A description of each format is kept in the repository, as a JSON schema that is made from the
//! format's types. [`check`] compares the two. It cannot tell if a value gets another meaning or
//! unit, so each crate also keeps files that were saved in each format, and tests that they open
//! as they should.

use std::{
    collections::BTreeSet,
    env, fs,
    path::{Path, PathBuf},
};

use schemars::JsonSchema;
use serde_json::{Map, Value, json};

use crate::Format;

/// The name of the environment variable that makes [`check`] write the descriptions.
const UPDATE: &str = "UPDATE_FORMATS";

/// What files in a format contain.
pub struct Description {
    /// The format's number.
    pub number: u32,
    schema: Value,
}

impl Description {
    /// Describes the format `T`, from its types.
    pub fn of<T: Format + JsonSchema>() -> Self {
        Self {
            number: T::NUMBER,
            schema: only_contents(schemars::schema_for!(T).to_value()),
        }
    }
}

/// Compares each of `formats` with its description in `folder`, such as `v1.json`, and panics
/// with what to do if they differ.
///
/// `released` is the newest format that a released version of distill saves, or 0 before the
/// first release. Files with these formats exist, so the only change that is allowed is an
/// addition to the newest format that can be left out.
///
/// With the environment variable `UPDATE_FORMATS`, the descriptions are written instead, if the
/// change is allowed.
pub fn check(formats: &[Description], released: u32, folder: &Path) {
    let update = env::var_os(UPDATE).is_some();
    let newest = formats.last().map_or(0, |format| format.number);
    assert!(released <= newest, "format {released} is not in the list");
    for Description { number, schema } in formats {
        let path = folder.join(format!("v{number}.json"));
        let kept = fs::read_to_string(&path).ok();
        let kept = kept.map(|text| serde_json::from_str::<Value>(&text).expect("it is JSON"));
        if kept.as_ref() == Some(schema) {
            continue;
        }
        let is_allowed = *number > released
            || (*number == newest && kept.is_some_and(|kept| only_adds(&kept, schema)));
        assert!(
            is_allowed,
            "Format {number} has changed, but there are files that have it, which could no \
             longer be read. Undo the change, and add a new format instead. \
             docs/architecture/FILE_FORMATS.md says how. The description is in {}.",
            path.display()
        );
        assert!(
            update,
            "Format {number} is not as described in {}. If this is on purpose, run \
             `mise run update-formats` and commit the description.",
            path.display()
        );
        let text = serde_json::to_string_pretty(schema).expect("a schema is JSON");
        fs::write(path, text + "\n").expect("the description can be written");
    }
}

/// The path and the contents of a sample in each format, from the first to the newest, which is
/// `T`. They show that files with these formats can still be opened. `path` gives the path of the
/// sample in the format with a number.
///
/// With the environment variable `UPDATE_FORMATS`, the sample in the newest format is first saved
/// again with `save`, unless that format is `released`. Those in older formats always stay as they
/// were saved, because distill can no longer save such files.
pub fn samples<T: Format>(
    released: u32,
    path: impl Fn(u32) -> PathBuf,
    save: impl FnOnce() -> Vec<u8>,
) -> Vec<(PathBuf, Vec<u8>)> {
    if env::var_os(UPDATE).is_some() {
        update_sample::<T>(released, &path, save);
    }
    let read = |path: PathBuf| match fs::read(&path) {
        Ok(contents) => (path, contents),
        Err(error) => panic!("{} cannot be read: {error}", path.display()),
    };
    (1..=T::NUMBER).map(path).map(read).collect()
}

fn update_sample<T: Format>(
    released: u32,
    path: impl Fn(u32) -> PathBuf,
    save: impl FnOnce() -> Vec<u8>,
) {
    if T::NUMBER > released {
        fs::write(path(T::NUMBER), save()).expect("the sample can be written");
    }
}

/// The parts of a schema that hold other schemas by name.
const NAMED: [&str; 2] = ["properties", "$defs"];

/// Whether `new` only differs from `old` by fields that can be left out, and by the types of
/// those. A new variant of an enum is not such an addition, as older versions cannot read it.
fn only_adds(old: &Value, new: &Value) -> bool {
    let (Value::Object(old), Value::Object(new)) = (old, new) else {
        return match (old, new) {
            (Value::Array(old), Value::Array(new)) => {
                old.len() == new.len() && old.iter().zip(new).all(|(old, new)| only_adds(old, new))
            }
            _ => old == new,
        };
    };
    // A new field that is needed also changes the list `required`, which is compared as it is.
    let nothing = json!({});
    let names: BTreeSet<_> = old.keys().chain(new.keys()).collect();
    names.into_iter().all(|name| {
        if !NAMED.contains(&name.as_str()) {
            return match (old.get(name), new.get(name)) {
                (Some(old), Some(new)) => only_adds(old, new),
                _ => false,
            };
        }
        let old = old.get(name).unwrap_or(&nothing).as_object();
        let new = new.get(name).unwrap_or(&nothing).as_object();
        let (Some(old), Some(new)) = (old, new) else {
            return false;
        };
        let mut old = old.iter();
        old.all(|(name, old)| new.get(name).is_some_and(|new| only_adds(old, new)))
    })
}

/// The parts of a schema that say nothing about a file: comments, the name of the Rust type, and
/// the version of JSON schema.
const NOT_IN_FILES: [&str; 3] = ["description", "title", "$schema"];

/// The schema without what says nothing about a file, as that can change freely.
fn only_contents(schema: Value) -> Value {
    match schema {
        Value::Object(schema) => {
            let mut kept = Map::new();
            for (name, value) in schema {
                let value = match value {
                    // The names in here are those of fields and types, and not of comments.
                    Value::Object(named) if NAMED.contains(&name.as_str()) => {
                        let named = named.into_iter();
                        named.map(|(n, value)| (n, only_contents(value))).collect()
                    }
                    _ if NOT_IN_FILES.contains(&name.as_str()) => continue,
                    value => only_contents(value),
                };
                kept.insert(name, value);
            }
            as_one_enum(kept)
        }
        Value::Array(values) => values.into_iter().map(only_contents).collect(),
        value => value,
    }
}

/// Variants without values are listed in one `enum`, except for those with a comment, which each
/// have a schema of their own. This puts them all in the list, sorted, so that adding a comment
/// changes nothing.
fn as_one_enum(mut schema: Map<String, Value>) -> Value {
    if let Some(Value::Array(names)) = schema.get_mut("enum") {
        names.sort_by_key(Value::to_string);
    }
    let Some(Value::Array(variants)) = schema.get_mut("oneOf") else {
        return schema.into();
    };
    let mut names = Vec::new();
    variants.retain(|variant| {
        if let Some(name) = variant.get("const") {
            names.push(name.clone());
        } else if let Some(Value::Array(several)) = variant.get("enum") {
            names.extend(several.iter().cloned());
        } else {
            return true;
        }
        false
    });
    if names.is_empty() {
        return schema.into();
    }
    names.sort_by_key(Value::to_string);
    variants.insert(0, json!({ "type": "string", "enum": names }));
    if variants.len() == 1 {
        let only = variants.remove(0);
        schema.remove("oneOf");
        schema.extend(only.as_object().cloned().unwrap_or_default());
    }
    schema.into()
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;

    use super::*;

    fn describe<T: JsonSchema>() -> Value {
        only_contents(schemars::schema_for!(T).to_value())
    }

    #[derive(Deserialize, JsonSchema)]
    #[allow(dead_code)]
    struct Lamp {
        watts: f32,
        color: Color,
    }

    #[derive(Deserialize, JsonSchema)]
    enum Color {
        Red,
        Blue,
    }

    #[test]
    fn an_addition_that_can_be_left_out_is_allowed() {
        #[derive(Deserialize, JsonSchema)]
        #[allow(dead_code)]
        struct WithShade {
            watts: f32,
            color: Color,
            #[serde(default)]
            shade: Option<Shade>,
        }
        #[derive(Deserialize, JsonSchema)]
        #[allow(dead_code)]
        struct Shade {
            height: f32,
        }
        let (old, new) = (describe::<Lamp>(), describe::<WithShade>());
        assert!(only_adds(&old, &new), "{old:#}\n{new:#}");
        assert!(!only_adds(&new, &old), "a field was removed");
    }

    #[test]
    fn other_changes_are_not_allowed() {
        #[derive(Deserialize, JsonSchema)]
        #[allow(dead_code)]
        struct Renamed {
            power: f32,
            color: Color,
        }
        #[derive(Deserialize, JsonSchema)]
        #[allow(dead_code)]
        struct OtherNumber {
            watts: u32,
            color: Color,
        }
        #[derive(Deserialize, JsonSchema)]
        #[allow(dead_code)]
        struct Needed {
            watts: f32,
            color: Color,
            height: f32,
        }
        mod more_colors {
            use super::*;

            #[derive(Deserialize, JsonSchema)]
            #[allow(dead_code)]
            pub struct Lamp {
                watts: f32,
                color: Color,
            }

            #[derive(Deserialize, JsonSchema)]
            enum Color {
                Red,
                Blue,
                Green,
            }
        }
        let old = describe::<Lamp>();
        for new in [
            describe::<Renamed>(),
            describe::<OtherNumber>(),
            describe::<Needed>(),
            describe::<more_colors::Lamp>(),
        ] {
            assert!(!only_adds(&old, &new), "{new:#}");
        }
    }

    #[test]
    fn comments_and_the_name_of_the_type_are_not_in_a_description() {
        /// It has comments.
        #[derive(Deserialize, JsonSchema)]
        #[allow(dead_code)]
        struct Commented {
            /// The power.
            watts: f32,
            /// The colour.
            color: Color,
        }
        mod commented {
            use super::*;

            #[derive(Deserialize, JsonSchema)]
            pub enum Color {
                /// Like a rose.
                Red,
                Blue,
            }
        }
        assert_eq!(describe::<Lamp>(), describe::<Commented>());
        assert_eq!(describe::<Color>(), describe::<commented::Color>());
    }

    #[test]
    fn a_released_format_must_not_change() {
        let folder = env::temp_dir().join(format!("distill-formats-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let format = |number, schema: &Value| Description {
            number,
            schema: schema.clone(),
        };
        let (old, new) = (json!({ "type": "string" }), json!({ "type": "number" }));
        fs::write(folder.join("v1.json"), old.to_string()).unwrap();
        fs::write(folder.join("v2.json"), new.to_string()).unwrap();
        let message = |formats: &[Description], released| {
            let check = std::panic::AssertUnwindSafe(|| check(formats, released, &folder));
            let panic = std::panic::catch_unwind(check).err()?;
            Some(*panic.downcast::<String>().unwrap())
        };
        assert_eq!(message(&[format(1, &old), format(2, &new)], 2), None);
        let released = message(&[format(1, &new), format(2, &new)], 1).unwrap();
        assert!(released.contains("add a new format"), "{released}");
        let not_released = message(&[format(1, &old), format(2, &old)], 1).unwrap();
        assert!(not_released.contains("update-formats"), "{not_released}");
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn only_the_sample_in_the_newest_format_is_saved_again() {
        #[derive(Deserialize, JsonSchema)]
        struct Old {}
        #[derive(Deserialize, JsonSchema)]
        struct New {}
        impl From<Old> for New {
            fn from(Old {}: Old) -> Self {
                Self {}
            }
        }
        crate::formats! {
            type Newest;
            1 => Old,
            2 => New,
        }
        assert_eq!(descriptions().len(), 2);

        let folder = env::temp_dir().join(format!("distill-samples-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let path = |number: u32| folder.join(number.to_string());
        let contents = || [1, 2].map(|number| fs::read_to_string(path(number)).unwrap());
        for number in [1, 2] {
            fs::write(path(number), "before").unwrap();
        }
        update_sample::<Newest>(2, path, || b"after".to_vec());
        assert_eq!(contents(), ["before", "before"]);
        update_sample::<Newest>(0, path, || b"after".to_vec());
        assert_eq!(contents(), ["before", "after"]);
        fs::remove_dir_all(&folder).unwrap();
    }
}
