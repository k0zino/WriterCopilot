//! Bounded, character-aware revision highlights shared by all frontends.

use similar::{ChangeTag, TextDiff};

pub type Segments = Vec<(String, bool)>;

pub fn changed(before: &str, after: &str) -> (Segments, Segments) {
    // Count characters, not UTF-8 bytes: a 7000-byte limit only allowed about
    // 2300 CJK characters before falling back to a whole-selection highlight.
    if before.chars().count().max(after.chars().count()) > 7000 {
        return (vec![(before.into(), true)], vec![(after.into(), true)]);
    }
    let mut old = Segments::new();
    let mut new = Segments::new();
    let append = |parts: &mut Segments, value: &str, highlighted| {
        if let Some((text, active)) = parts.last_mut()
            && *active == highlighted
        {
            text.push_str(value);
        } else {
            parts.push((value.into(), highlighted));
        }
    };
    for change in TextDiff::from_chars(before, after).iter_all_changes() {
        if change.tag() != ChangeTag::Insert {
            append(&mut old, change.value(), change.tag() == ChangeTag::Delete);
        }
        if change.tag() != ChangeTag::Delete {
            append(&mut new, change.value(), change.tag() == ChangeTag::Insert);
        }
    }
    (old, new)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_cjk_selections_keep_a_useful_diff() {
        let before = format!("{}旧", "甲".repeat(3000));
        let after = format!("{}新", "甲".repeat(3000));
        let (_, new) = changed(&before, &after);
        assert!(new.iter().any(|(text, changed)| *changed && text == "新"));
        assert!(!new.iter().all(|(_, changed)| *changed));
    }

    #[test]
    fn highlights_only_changes_in_cjk_selection() {
        let (old, new) = changed("中文🙂原稿", "中文🙂定稿");
        assert_eq!(
            old,
            [
                ("中文🙂".into(), false),
                ("原".into(), true),
                ("稿".into(), false)
            ]
        );
        assert_eq!(
            new,
            [
                ("中文🙂".into(), false),
                ("定".into(), true),
                ("稿".into(), false)
            ]
        );
    }
}
