//! Fuzzy matching for the command palette.

use super::CommandSpec;

/// Score `text` against `query` as a case-insensitive subsequence match.
///
/// Returns the score (higher is better) and the char indices of `text` that matched, or
/// `None` if `query` is not a subsequence. Matches at word starts, at the very start and
/// in consecutive runs score higher; skipped characters cost a little.
pub fn fuzzy_match(query: &str, text: &str) -> Option<(i32, Vec<usize>)> {
    let query: Vec<char> = query
        .chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect();
    if query.is_empty() {
        return Some((0, Vec::new()));
    }
    let chars: Vec<char> = text.chars().collect();
    let mut indices = Vec::with_capacity(query.len());
    let mut score = 0;
    let mut qi = 0;
    let mut last: Option<usize> = None;
    for (i, c) in chars.iter().enumerate() {
        if qi == query.len() {
            break;
        }
        if c.to_lowercase().eq(std::iter::once(query[qi])) {
            score += 10;
            let word_start = i == 0
                || !chars[i - 1].is_alphanumeric()
                || (chars[i - 1].is_lowercase() && c.is_uppercase());
            if word_start {
                score += 20;
            }
            if i == 0 {
                score += 15;
            }
            match last {
                Some(l) if l + 1 == i => score += 15,
                Some(l) => score -= (i - l - 1).min(10) as i32,
                None => score -= i.min(10) as i32,
            }
            indices.push(i);
            last = Some(i);
            qi += 1;
        }
    }
    if qi < query.len() {
        return None;
    }
    // Prefer shorter candidates among equal matches.
    score -= (chars.len() / 8) as i32;
    Some((score, indices))
}

/// A palette result.
#[derive(Debug, Clone)]
pub struct Ranked {
    /// The command.
    pub spec: &'static CommandSpec,
    /// Char indices of the name that matched, for highlighting.
    pub indices: Vec<usize>,
}

/// Rank commands for the palette. An empty query lists recent commands first, then the
/// rest in registry order; otherwise names are fuzzy-matched, with a bonus for recent
/// commands and a weak fallback on tooltips.
pub fn rank_commands(query: &str, specs: &'static [CommandSpec], recent: &[String]) -> Vec<Ranked> {
    let recency = |id: &str| {
        recent
            .iter()
            .position(|r| r == id)
            .map_or(0, |i| 12 - i.min(10) as i32)
    };
    let mut scored: Vec<(i32, usize, Ranked)> = specs
        .iter()
        .enumerate()
        .filter(|(_, s)| s.id != "command_palette")
        .filter_map(|(order, spec)| {
            let (score, indices) = match fuzzy_match(query, spec.name) {
                Some(m) => m,
                None => {
                    let q = query.trim().to_lowercase();
                    if q.len() >= 3 && spec.tooltip.to_lowercase().contains(&q) {
                        (-50, Vec::new())
                    } else {
                        return None;
                    }
                }
            };
            Some((score + recency(spec.id), order, Ranked { spec, indices }))
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    scored.into_iter().map(|(_, _, r)| r).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::registry;

    #[test]
    fn ranks_commands() {
        let top = |q: &str| rank_commands(q, registry::all(), &[])[0].spec.id;
        assert_eq!(top("extr"), "extrude");
        assert_eq!(top("fil"), "fillet");
        assert_eq!(top("pp"), "press_pull");
        assert_eq!(top("hollow"), "shell", "tooltip fallback");
        assert!(rank_commands("zzzz", registry::all(), &[]).is_empty());
    }

    #[test]
    fn recent_commands_lead_an_empty_query() {
        let recent = vec!["hole".to_owned(), "fillet".to_owned()];
        let ranked = rank_commands("", registry::all(), &recent);
        assert_eq!(ranked[0].spec.id, "hole");
        assert_eq!(ranked[1].spec.id, "fillet");
        assert!(ranked.iter().all(|r| r.spec.id != "command_palette"));
    }

    #[test]
    fn subsequence_required() {
        assert!(fuzzy_match("ext", "Extrude").is_some());
        assert!(fuzzy_match("xet", "Extrude").is_none());
        assert_eq!(fuzzy_match("", "Extrude"), Some((0, vec![])));
    }

    #[test]
    fn case_and_whitespace_insensitive() {
        let (_, idx) = fuzzy_match("P P", "Press Pull").unwrap();
        assert_eq!(idx, [0, 6]);
    }

    #[test]
    fn prefix_and_word_starts_rank_higher() {
        let score = |q, t| fuzzy_match(q, t).unwrap().0;
        assert!(score("fil", "Fillet") > score("fil", "Fit Point Spline"));
        assert!(score("rp", "Rectangular Pattern") > score("rp", "Sharp"));
        assert!(score("ext", "Extrude") > score("ext", "Sketch Text"));
        assert!(score("hole", "Hole") > score("hole", "Holes from sketch"));
    }

    #[test]
    fn indices_are_chars_not_bytes() {
        let (_, idx) = fuzzy_match("äb", "ä b").unwrap();
        assert_eq!(idx, [0, 2]);
    }
}
