//! Fuzzy matching for the command palette (server search ranking and the
//! client-side action list share it, so both order results the same way).

/// Score how well `query` matches `text` (higher is better), or `None` when
/// the query's characters don't all appear in order. Case-insensitive;
/// whitespace in the query is ignored. Consecutive runs, matches at word
/// starts and a prefix match score higher; gaps and long texts cost a little.
pub fn score(query: &str, text: &str) -> Option<i32> {
    let q: Vec<char> = query
        .chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect();
    if q.is_empty() {
        return Some(0);
    }
    let t: Vec<char> = text.chars().flat_map(char::to_lowercase).collect();
    let raw: Vec<char> = text.chars().collect();
    let word_start = |i: usize| -> bool {
        if i == 0 {
            return true;
        }
        let prev = t.get(i - 1).copied().unwrap_or(' ');
        let cur_upper = raw.get(i).is_some_and(|c| c.is_uppercase());
        let prev_lower = raw.get(i - 1).is_some_and(|c| c.is_lowercase());
        !prev.is_alphanumeric() || (cur_upper && prev_lower)
    };
    // Greedy left-to-right match, preferring word starts when available.
    let mut score = 0i32;
    let mut ti = 0usize;
    let mut last: Option<usize> = None;
    for (qi, qc) in q.iter().enumerate() {
        // Prefer the next occurrence at a word start, unless it would break a
        // consecutive run.
        let next = (ti..t.len()).find(|&i| t[i] == *qc)?;
        let consecutive = last.is_some_and(|l| l + 1 == next);
        let pick = if consecutive || word_start(next) {
            next
        } else {
            (next..t.len())
                .find(|&i| t[i] == *qc && word_start(i))
                .filter(|&i| {
                    // Only jump if the rest of the query still fits.
                    let rest = &q[qi + 1..];
                    let mut j = i + 1;
                    rest.iter().all(|c| {
                        while j < t.len() && t[j] != *c {
                            j += 1;
                        }
                        let ok = j < t.len();
                        j += 1;
                        ok
                    })
                })
                .unwrap_or(next)
        };
        score += 10;
        if word_start(pick) {
            score += 8;
        }
        if last.is_some_and(|l| l + 1 == pick) {
            score += 12;
        } else if let Some(l) = last {
            score -= ((pick - l - 1) as i32).min(10);
        }
        if pick == 0 && qi == 0 {
            score += 15;
        }
        last = Some(pick);
        ti = pick + 1;
    }
    // Exact and whole-prefix matches first; shorter texts break ties.
    let ql: String = q.iter().collect();
    let tl: String = t.iter().filter(|c| !c.is_whitespace()).collect();
    if tl == ql {
        score += 50;
    } else if tl.starts_with(&ql) {
        score += 20;
    }
    score -= (t.len() as i32 / 8).min(10);
    Some(score)
}

/// Escape `%`, `_` and `\` for a SQL `LIKE` pattern.
pub fn like_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if matches!(c, '%' | '_' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// A `LIKE` pattern (lower-case) that matches texts containing the query's
/// characters in order (`abc` → `%a%b%c%`), so SQL can pre-filter what
/// [`score`] ranks.
pub fn like_pattern(query: &str) -> String {
    let mut p = String::from("%");
    for c in query
        .chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
    {
        p.push_str(&like_escape(&c.to_string()));
        p.push('%');
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subsequence_required() {
        assert!(score("mt", "My Tasks").is_some());
        assert!(score("yt", "My Tasks").is_some());
        assert!(score("tm", "My Tasks").is_none());
        assert!(score("xyz", "My Tasks").is_none());
        assert_eq!(score("", "anything"), Some(0));
    }

    #[test]
    fn ranking() {
        let s = |q, t| score(q, t).unwrap();
        // Word starts beat scattered letters.
        assert!(s("mt", "My Tasks") > s("mt", "Smart"));
        // Prefix and exact matches first.
        assert!(s("inbox", "Inbox") > s("inbox", "Go to Inbox"));
        assert!(s("proj", "Project plan") > s("proj", "My project"));
        // Consecutive runs beat gaps.
        assert!(s("dark", "Toggle dark mode") > s("dark", "Dashboard markers"));
        // camelCase boundaries count as word starts.
        assert!(s("ws", "WebhookSettings") > s("ws", "Answers"));
    }

    #[test]
    fn patterns() {
        assert_eq!(like_pattern("Ab c"), "%a%b%c%");
        assert_eq!(like_pattern("50%_"), "%5%0%\\%%\\_%");
    }
}
