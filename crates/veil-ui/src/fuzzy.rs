//! Small fuzzy scorer for the command palette and tab filter.
//!
//! A query matches when every whitespace separated term is a case-insensitive
//! subsequence of the text. Higher scores are better: consecutive characters and
//! characters at word starts are rewarded, gaps are penalised.

const BONUS_CONSECUTIVE: i32 = 5;
const BONUS_WORD_START: i32 = 8;
const BONUS_FIRST: i32 = 4;
const BASE: i32 = 1;
const GAP_PENALTY: i32 = 1;
const MAX_GAP_PENALTY: i32 = 6;

fn is_boundary(prev: Option<char>) -> bool {
    match prev {
        None => true,
        Some(c) => !c.is_alphanumeric(),
    }
}

/// Score of one term against `text` (best of a greedy-from-each-start scan).
fn score_term(term: &[char], text: &[char]) -> Option<i32> {
    if term.is_empty() {
        return Some(0);
    }
    let lower: Vec<char> = text.iter().map(|c| c.to_lowercase().next().unwrap_or(*c)).collect();
    let mut best: Option<i32> = None;
    // Try each position of the first term char as the start of the greedy match.
    for start in 0..lower.len() {
        if lower[start] != term[0] {
            continue;
        }
        let mut score = 0;
        let mut ti = 0;
        let mut last: Option<usize> = None;
        for (i, &c) in lower.iter().enumerate().skip(start) {
            if ti < term.len() && c == term[ti] {
                let prev = if i == 0 { None } else { Some(text[i - 1]) };
                score += BASE;
                if is_boundary(prev) {
                    score += BONUS_WORD_START;
                }
                if i == 0 {
                    score += BONUS_FIRST;
                }
                match last {
                    Some(l) if l + 1 == i => score += BONUS_CONSECUTIVE,
                    Some(l) => score -= ((i - l - 1) as i32 * GAP_PENALTY).min(MAX_GAP_PENALTY),
                    None => {}
                }
                last = Some(i);
                ti += 1;
            }
        }
        if ti == term.len() {
            best = Some(best.map_or(score, |b| b.max(score)));
        }
    }
    best
}

/// `None` when `query` does not match `text`. An empty query matches everything with 0.
pub fn score(query: &str, text: &str) -> Option<i32> {
    let text_chars: Vec<char> = text.chars().collect();
    let mut total = 0;
    let mut any = false;
    for term in query.split_whitespace() {
        any = true;
        let t: Vec<char> = term.chars().map(|c| c.to_lowercase().next().unwrap_or(c)).collect();
        total += score_term(&t, &text_chars)?;
    }
    if !any {
        return Some(0);
    }
    // Prefer shorter texts a little when scores tie.
    Some(total * 4 - (text_chars.len().min(200) as i32) / 8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subsequence_required() {
        assert!(score("nt", "New Tab").is_some());
        assert!(score("tn", "New Tab").is_none());
        assert!(score("xyz", "New Tab").is_none());
        assert_eq!(score("", "anything"), Some(0));
        assert_eq!(score("   ", "anything"), Some(0));
    }

    #[test]
    fn case_insensitive() {
        assert!(score("NEW", "new tab").is_some());
        assert!(score("new", "NEW TAB").is_some());
    }

    #[test]
    fn word_starts_beat_scattered() {
        let a = score("nt", "New Tab").unwrap();
        let b = score("nt", "Reconnect").unwrap();
        assert!(a > b, "{a} <= {b}");
    }

    #[test]
    fn consecutive_beats_gapped() {
        let a = score("tab", "Close tab").unwrap();
        let b = score("tab", "Xtxaxb").unwrap();
        assert!(a > b, "{a} <= {b}");
    }

    #[test]
    fn prefix_ranks_first() {
        let mut v = ["Reopen closed tab", "New tab", "Close tab", "Toggle sidebar"];
        v.sort_by_key(|t| std::cmp::Reverse(score("tab", t).unwrap_or(i32::MIN)));
        assert!(v[0] == "New tab" || v[0] == "Close tab");
        assert_eq!(*v.last().unwrap(), "Toggle sidebar");
    }

    #[test]
    fn all_terms_must_match() {
        assert!(score("new tab", "Open a new tab").is_some());
        assert!(score("new foo", "Open a new tab").is_none());
    }

    #[test]
    fn unicode_does_not_panic() {
        assert!(score("é", "Café").is_some());
        assert!(score("日本", "日本語のページ").is_some());
    }
}
