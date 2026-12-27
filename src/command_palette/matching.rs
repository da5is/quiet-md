//! How well what is typed fits a command: each word typed is looked for by its letters, in order,
//! in the command's label, its menu and its other names. Letters at the start of a word and in a run
//! count most, so `tdm` and `dark` both find Toggle Dark Mode.

/// How well `q` fits; none when a word of it is nowhere.
pub(super) fn score(q: &str, label: &str, group: &str, also: &[String]) -> Option<i32> {
    let mut total = 0;
    for word in q.split_whitespace() {
        let word = fold(word);
        // its own label first, then its other names, its menu's name last
        let own = letters(&word, &fold(label));
        let other = also.iter().filter_map(|a| letters(&word, &fold(a))).max().map(|s| s - 3);
        let menu = letters(&word, &fold(group)).map(|s| s / 2 - 4);
        total += own.max(other).max(menu)?;
    }
    // the same letters in a shorter label fit it better
    Some(total * 4 - label.chars().count().min(40) as i32 / 4)
}

fn fold(s: &str) -> Vec<char> { s.chars().flat_map(char::to_lowercase).collect() }

/// The best way `q`'s letters lie in `text`, in order; none when they don't, or lie scattered.
fn letters(q: &[char], text: &[char]) -> Option<i32> {
    if q.is_empty() { return Some(0) }
    if q.len() > text.len() { return None }
    let start = |j: usize| j == 0 || !text[j - 1].is_alphanumeric() || !text[j].is_ascii() && text[j].is_alphanumeric();
    // best[j]: the best with the letter before at `j`
    let mut best: Vec<Option<i32>> = vec![None; text.len()];
    for (i, c) in q.iter().enumerate() {
        let mut next = vec![None; text.len()];
        let mut far: Option<i32> = None;
        for j in 0..text.len() {
            if j >= 2 { far = far.max(best[j - 2]); }
            if text[j] != *c { continue }
            let here = if start(j) { 5 } else { 0 };
            next[j] = if i == 0 { Some(here + i32::from(j == 0) * 3 - i32::from(!start(j)) * 2) }
                else { (j > 0).then(|| best[j - 1]).flatten().map(|s| s + here.max(4)).max(far.map(|s| s + here - 2)) };
        }
        best = next;
    }
    // each letter a word's start or beside the last, but for one in three
    best.into_iter().flatten().max().filter(|s| *s >= q.len() as i32 * 2 - 2)
}
