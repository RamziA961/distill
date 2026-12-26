//! Finding things by typing a few letters of what is wanted.

/// Those of `items` with a word starting with each of `search` in what `text` tells of them,
/// those with all of it in their `title` first.
pub(super) fn found<T>(
    items: impl IntoIterator<Item = T>,
    search: &str,
    title: impl Fn(&T) -> String,
    text: impl Fn(&T) -> String,
) -> Vec<T> {
    let search = search.to_lowercase();
    let wanted: Vec<&str> = words(&search).collect();
    let has = |text: String| {
        let text = text.to_lowercase();
        (wanted.iter()).all(|wanted| words(&text).any(|word| word.starts_with(wanted)))
    };
    let (mut titled, told): (Vec<T>, Vec<T>) = (items.into_iter())
        .filter(|item| has(format!("{} {}", title(item), text(item))))
        .partition(|item| has(title(item)));
    titled.extend(told);
    titled
}

/// The words of `text`, and those a name in it is made of: `round_box` has two.
fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_are_found_from_their_start_and_in_names_first() {
        let items = [
            ("weave", "Cloth over the whole model."),
            ("box", "A square hole."),
            ("drain_hole", "Lets resin out."),
        ];
        let names = |search: &str| -> Vec<&str> {
            let found = found(items, search, |item| item.0.into(), |item| item.1.into());
            found.into_iter().map(|item| item.0).collect()
        };
        assert_eq!(names("hole"), ["drain_hole", "box"]);
        assert_eq!(names("Drain_Ho"), ["drain_hole"]);
        assert_eq!(names("hole squ"), ["box"]);
        assert_eq!(names(" "), ["weave", "box", "drain_hole"]);
        assert!(names("lathe").is_empty());
    }
}
