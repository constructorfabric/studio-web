//! Which pairs to judge when there are more than were asked for: a quick look
//! at many at once puts those that likely disagree first.

use serde::Deserialize;

use super::pairs::Pair;
use super::{Model, Question, Stop, ask, each};

const SYSTEM: &str = include_str!("prompts/rank.txt");
const AT_ONCE: usize = 20;
/// Pairs looked at for each one judged; the closest go first.
const LOOKED_AT: usize = 10;

#[derive(Deserialize)]
struct Says {
    scores: Vec<Score>,
}

#[derive(Deserialize)]
struct Score {
    pair: usize,
    score: f32,
}

/// The `most` pairs likeliest to disagree; those not scored come last, in
/// their order.
pub(super) async fn likeliest<M: Model>(
    m: &M,
    mut pairs: Vec<Pair>,
    most: usize,
) -> Result<Vec<Pair>, Stop> {
    if pairs.len() <= most {
        return Ok(pairs);
    }
    pairs.truncate(most.saturating_mul(LOOKED_AT));
    let batches: Vec<(Question, usize)> = pairs.chunks(AT_ONCE).map(question).collect();
    let scored = each(m, "ranking", batches, |(question, of)| async move {
        let check = |a: Says| {
            let known = a.scores.iter().filter(|s| (1..=of).contains(&s.pair));
            if known.count() < of.div_ceil(2) {
                return Err("a score is needed for every pair".to_owned());
            }
            let mut out = vec![0.0; of];
            for s in a.scores.iter().filter(|s| (1..=of).contains(&s.pair)) {
                out[s.pair - 1] = s.score;
            }
            Ok(out)
        };
        let answer = ask(m, &question, check).await?;
        Ok::<_, Stop>(answer.map_or_else(|| vec![0.0; of], |a| a.says))
    })
    .await?;
    let mut ranked: Vec<(f32, Pair)> = scored.into_iter().flatten().zip(pairs).collect();
    ranked.sort_by(|a, b| b.0.total_cmp(&a.0));
    Ok(ranked.into_iter().take(most).map(|(_, p)| p).collect())
}

fn question(pairs: &[Pair]) -> (Question, usize) {
    let mut prompt = String::new();
    for (i, pair) in pairs.iter().enumerate() {
        prompt += &format!("Pair {}: \"{}\" ({})\n", i + 1, pair.subject, pair.aspect);
        for (name, s) in ["A", "B"].iter().zip(&pair.sides) {
            prompt += &format!(
                "{name} (`{}` line {}): \"{}\"; read as: {}\n",
                s.path, s.first_line, s.quote, s.value
            );
        }
        prompt.push('\n');
    }
    let question = Question {
        system: SYSTEM.to_owned(),
        prompt,
        max_tokens: 3000,
    };
    (question, pairs.len())
}
