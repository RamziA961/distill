# File formats

How the files that distill saves can change without losing what people have made. This
covers object files (`.distill`). [App](APP.md#the-open-object) describes what is in one.

## The format number

`object.ron` starts with the number of its format, such as `format: 1`. It is read before
anything else:

- **The current format** is read as it is.
- **An older one** is brought up to date, one format at a time. This happens in memory when
  the object is opened. The file itself only changes when it is saved.
- **A newer one** is refused, with a request to update distill, because guessing at its
  meaning could go wrong.

## When the number goes up

It goes up with a breaking change, which is one that an older version of distill would
misread or could not read.

| Change | Breaking |
| --- | --- |
| Something is renamed or removed | Yes |
| Something gets another meaning or unit | Yes |
| A new field that older versions must know about, such as a new kind of source or step | Yes |
| A new field that has a default and that older versions can ignore | No |

**Until the alpha, the number stays at 1**, even with a breaking change, because nobody
depends on saved objects yet.

## Making a breaking change

In this example, the format goes from 1 to 2 and the contents of `object.ron` are the type
`ObjectText`.

1. Copy the type as it is now to `ObjectText1`, with every type inside it that changes. The
   copy describes files that exist, so it must never change again.
2. Make the copy the first format, and the changed type the one after it:

   ```rust
   distill_format::first_format!(ObjectText1);

   impl Format for ObjectText {
       const NUMBER: u32 = 2;
       type Previous = ObjectText1;
   }
   ```

3. Write the conversion, `impl From<ObjectText1> for ObjectText`. It cannot fail, so decide
   there what becomes of values that no longer fit.
4. Add an object that was saved in the old format to the tests, and check that it opens as
   it should. Keep the file as distill wrote it, and never save it again.

The next change does the same with `ObjectText2`, whose previous format is `ObjectText1`.
The conversion that is already there then ends at `ObjectText2`, and is otherwise left as it
is. The code does not compile if a format is left out.

The conversions are between Rust types, not edits of the text, so that the compiler checks
them and they work for a file in any language.

## What the number does not cover

An object holds its scripts, but they call the functions of distill's own library. If one of
those is renamed or gives another result, an object can break or change its shape although
its format is the same. **How to change library functions is yet to be decided.** Until
then, treat such a change as one that can break saved objects.

## Code

| Subject | Code |
| --- | --- |
| Choosing the format and converting | `crates/distill_format/src/lib.rs` |
| Object files | `crates/distill_core/src/object.rs` |
