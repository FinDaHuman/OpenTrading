//! Ranks lessons for a keyword search: the words asked, without diacritics or case, found in a lesson's title,
//! summary, tags and the names it applies to. A word in the title counts a little more.

use super::topics::fold_name;
use crate::memory::render::Lesson;
use std::collections::HashSet;

const MAX_RESULTS: usize = 5;

fn words(text: &str) -> Vec<String> {
    ot_base::re!(r"[^\p{L}\p{N}]+")
        .split(&fold_name(text))
        .filter(|w| !w.is_empty())
        .map(str::to_owned)
        .collect()
}

pub fn rank_lessons(query: &str, lessons: Vec<Lesson>) -> Vec<Lesson> {
    let asked: HashSet<String> = words(query).into_iter().collect();
    let score = |l: &Lesson| {
        let title = words(&l.title);
        let rest = std::iter::once(&l.summary)
            .chain(&l.tags)
            .chain(&l.applies_to_display);
        let all: HashSet<String> = rest.flat_map(|t| words(t)).chain(title.iter().cloned()).collect();
        asked
            .iter()
            .map(|w| 2 * usize::from(all.contains(w)) + usize::from(title.contains(w)))
            .sum::<usize>()
    };
    let mut ranked: Vec<(usize, Lesson)> = lessons
        .into_iter()
        .map(|l| (score(&l), l))
        .filter(|(s, _)| *s > 0)
        .collect();
    ranked.sort_by_key(|(score, l)| (std::cmp::Reverse(*score), l.id));
    ranked.into_iter().take(MAX_RESULTS).map(|(_, l)| l).collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn as_before() {
        for case in ot_golden::calls("core/memory/notebook/lesson-search", "rankLessons") {
            let ids =
                |v: &serde_json::Value| serde_json::from_value::<Vec<Lesson>>(ot_golden::plain(v)).unwrap();
            let got: Vec<i64> = rank_lessons(case.args[0].as_str().unwrap(), ids(&case.args[1]))
                .iter()
                .map(|l| l.id)
                .collect();
            let want: Vec<i64> = ids(&case.outcome.unwrap()).iter().map(|l| l.id).collect();
            assert_eq!(got, want, "{}", case.args[0]);
        }
    }
}
