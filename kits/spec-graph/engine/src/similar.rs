//! The nearest name to a misspelt one, as Python's `difflib.get_close_matches` picks it.

/// The best of `names` at least 0.6 alike; of equals, the last in order.
pub(crate) fn closest<'a>(word: &str, names: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    let b: Vec<char> = word.chars().collect();
    names
        .into_iter()
        .map(|n| (ratio(&n.chars().collect::<Vec<_>>(), &b), n))
        .filter(|(score, _)| *score >= 0.6)
        .max_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(y.1)))
        .map(|(_, n)| n)
}

fn ratio(a: &[char], b: &[char]) -> f64 {
    if a.is_empty() && b.is_empty() {
        return 1.0;
    }
    #[allow(clippy::cast_precision_loss)]
    let share = 2.0 * matched(a, b) as f64 / (a.len() + b.len()) as f64;
    share
}

/// The characters in the longest common block and, recursively, on both sides of it.
fn matched(a: &[char], b: &[char]) -> usize {
    let (mut at_a, mut at_b, mut len) = (0, 0, 0);
    let mut before = vec![0; b.len() + 1];
    for (i, x) in a.iter().enumerate() {
        let mut row = vec![0; b.len() + 1];
        for (j, y) in b.iter().enumerate() {
            if x == y {
                row[j + 1] = before[j] + 1;
                if row[j + 1] > len {
                    len = row[j + 1];
                    (at_a, at_b) = (i + 1 - len, j + 1 - len);
                }
            }
        }
        before = row;
    }
    if len == 0 {
        return 0;
    }
    len + matched(&a[..at_a], &b[..at_b]) + matched(&a[at_a + len..], &b[at_b + len..])
}
