use std::collections::HashSet;

pub fn search_terms(input: &str) -> Vec<String> {
    let mut terms = Vec::new();
    let mut seen = HashSet::new();

    for raw in input.split(|c: char| !(c.is_alphanumeric() || c == '_')) {
        if raw.is_empty() {
            continue;
        }

        push_unique(&mut terms, &mut seen, raw.to_lowercase());

        for snake_part in raw.split('_').filter(|part| !part.is_empty()) {
            push_unique(&mut terms, &mut seen, snake_part.to_lowercase());
            for alpha_digit_part in split_alpha_digit_runs(snake_part) {
                push_unique(&mut terms, &mut seen, alpha_digit_part.to_lowercase());
            }
            for camel_part in split_identifier(snake_part) {
                push_unique(&mut terms, &mut seen, camel_part.to_lowercase());
            }
        }
    }

    add_non_ascii_bigrams(input, &mut terms, &mut seen);
    terms
}

pub fn index_text(input: &str) -> String {
    search_terms(input).join(" ")
}

fn push_unique(terms: &mut Vec<String>, seen: &mut HashSet<String>, value: String) {
    if !value.is_empty() && seen.insert(value.clone()) {
        terms.push(value);
    }
}

fn split_alpha_digit_runs(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut current_is_digit: Option<bool> = None;

    for ch in input.chars() {
        let is_digit = ch.is_ascii_digit();
        match current_is_digit {
            Some(previous) if previous != is_digit => {
                if !current.is_empty() {
                    out.push(std::mem::take(&mut current));
                }
                current_is_digit = Some(is_digit);
            }
            None => current_is_digit = Some(is_digit),
            _ => {}
        }
        current.push(ch);
    }

    if !current.is_empty() {
        out.push(current);
    }
    out
}

fn split_identifier(input: &str) -> Vec<String> {
    let chars: Vec<char> = input.chars().collect();
    if chars.len() <= 1 {
        return vec![input.to_string()];
    }

    let mut out = Vec::new();
    let mut start = 0usize;

    for i in 1..chars.len() {
        let prev = chars[i - 1];
        let current = chars[i];
        let next = chars.get(i + 1).copied();

        let lower_to_upper = prev.is_lowercase() && current.is_uppercase();
        let acronym_boundary = prev.is_uppercase()
            && current.is_uppercase()
            && next.is_some_and(char::is_lowercase);
        let alpha_digit_boundary = prev.is_alphabetic() != current.is_alphabetic()
            && (prev.is_ascii_digit() || current.is_ascii_digit());

        if lower_to_upper || acronym_boundary || alpha_digit_boundary {
            out.push(chars[start..i].iter().collect());
            start = i;
        }
    }

    out.push(chars[start..].iter().collect());
    out
}

fn add_non_ascii_bigrams(
    input: &str,
    terms: &mut Vec<String>,
    seen: &mut HashSet<String>,
) {
    let mut run = Vec::new();

    let flush = |run: &mut Vec<char>, terms: &mut Vec<String>, seen: &mut HashSet<String>| {
        if run.len() >= 2 {
            for pair in run.windows(2) {
                let token: String = pair.iter().collect();
                push_unique(terms, seen, token);
            }
        }
        run.clear();
    };

    for ch in input.chars() {
        if !ch.is_ascii() && !ch.is_whitespace() && !ch.is_ascii_punctuation() {
            run.push(ch);
        } else {
            flush(&mut run, terms, seen);
        }
    }
    flush(&mut run, terms, seen);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_code_identifiers() {
        let terms = search_terms("OAuth2CallbackHandler verify_email");
        for expected in [
            "oauth2callbackhandler",
            "oauth",
            "2",
            "callback",
            "handler",
            "verify_email",
            "verify",
            "email",
        ] {
            assert!(terms.iter().any(|term| term == expected), "missing {expected}");
        }
    }

    #[test]
    fn emits_japanese_bigrams() {
        let terms = search_terms("有効期限");
        assert!(terms.iter().any(|term| term == "有効"));
        assert!(terms.iter().any(|term| term == "効期"));
        assert!(terms.iter().any(|term| term == "期限"));
    }
}
