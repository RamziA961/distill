# File formats

How the files that distill saves can change without losing what people have made. This
covers object files (`.distill`) and the settings. [App](APP.md#the-open-object) describes
what is in an object file, which is the example here.

## The format number

`object.ron` starts with the number of its format, such as `format: 1`. It is read before
anything else:

- **The current format** is read as it is.
- **An older one** is brought up to date, one format at a time. This happens in memory when
  the object is opened. The file itself only changes when it is saved.
- **A newer one** is refused, with a request to update distill, because guessing at its
  meaning could go wrong.

The user's settings, in `settings.json`, work in the same way, with two differences. A file
without a number has format 1, because someone may write it by hand. If the format is newer,
agents are turned off, because the user may have done so in that file, and distill does not
write to it.

## When the number goes up

It goes up with a breaking change, which is one that an older version of distill would
misread or could not read.

| Change | Breaking |
| --- | --- |
| Something is renamed or removed | Yes |
| Something gets another meaning or unit | Yes |
| A built-in step or a value of one is renamed or removed, or a limit gets narrower | Yes |
| A new field that older versions must know about, such as a new kind of source or step | Yes |
| A new field that has a default and that older versions can ignore | No |

**Until the alpha, the number stays at 1**, even with a breaking change, because nobody
depends on saved objects yet.

## Where formats are

Each kind of file has a `format` module. Only the code in it knows that files have versions.
The rest of distill works with its own types, such as `ObjectFile`, which can be renamed and
changed freely.

- `format.rs` lists the formats, and converts between the newest one and distill's own
  types. Values are checked there, after an old file has been brought up to date.
- `format/v1.rs` and those after it each describe one format, as plain data without checks.
  They describe files that exist, so **a format must not change once files have it**. The
  only exception is an addition to the newest that is not a breaking change.

## Making a breaking change

In this example, the format of objects goes from 1 to 2, because steps get `hidden` instead
of `enabled`.

1. Add `format/v2.rs` with the types that change, and those that contain them. Here, these
   are `Step` and `Object`. Use the types of `v1` for everything else.
2. Write the conversion in it, `impl From<v1::Object> for Object`. It cannot fail, so decide
   there what becomes of values that no longer fit, such as one past a new limit.
3. Add the format to the list in `format.rs`, and convert between it and distill's own types
   there instead of `v1`:

   ```rust
   distill_format::formats! {
       type Newest;
       1 => v1::Object,
       2 => v2::Object,
   }
   ```

4. Add an object that was saved in the old format to the tests, and check that it opens as
   it should. Keep the file as distill wrote it, and never save it again.

The code does not compile if a number is left out of the list, or if a format has no
conversion from the one before. The conversions are between Rust types, not edits of the
text, so that the compiler checks them and they work for a file in any language.

## What the number does not cover

An object holds its scripts, but they call the functions of distill's own library. If one of
those is renamed or gives another result, an object can break or change its shape although
its format is the same. **How to change library functions is yet to be decided.** Until
then, treat such a change as one that can break saved objects.

## Code

| Subject | Code |
| --- | --- |
| Choosing the format and converting | `crates/distill_format/src/lib.rs` |
| Object files | `crates/distill_core/src/object/format.rs` |
| Settings | `crates/distill_local/src/settings/format.rs` |
