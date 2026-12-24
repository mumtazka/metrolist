use crate::catalog::{Item, Section};
use std::{cmp::Reverse, collections::HashSet};
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

/// Rerank retrieved candidates without losing the catalog's ordering on ties.
pub fn rank(sections: &mut [Section], query: &str, familiar: &HashSet<String>, mixed: bool) {
    let query = normalize(query);
    let terms: Vec<_> = query.split_whitespace().collect();
    if terms.is_empty() {
        return;
    }
    let score = |item: &Item| relevance(item, &query, &terms);
    for section in sections.iter_mut() {
        section.items.sort_by_cached_key(|item| {
            let (id, _, _, _) = item.parts();
            let relevance = score(item);
            Reverse((relevance, relevance >= 60 && familiar.contains(id)))
        });
    }
    if mixed {
        // A strong match in an artist or album shelf should be as easy to find as a song.
        // Keep the catalog's section order when the query does not identify a specific item.
        sections.sort_by_cached_key(|section| {
            let score = section.items.first().map_or(0, score);
            Reverse(if score >= 100 { score } else { 0 })
        });
    }
}

fn normalize(value: &str) -> String {
    let text: String = value
        .nfkd()
        .filter(|c| !is_combining_mark(*c))
        .flat_map(char::to_lowercase)
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect();
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn relevance(item: &Item, query: &str, terms: &[&str]) -> u8 {
    let (_, title, artist, _) = item.parts();
    let title = normalize(title);
    let detail = normalize(artist);
    let album = match item {
        Item::Song(track) => track.album.as_deref().map(normalize).unwrap_or_default(),
        _ => String::new(),
    };
    if title == query {
        return 110;
    }
    if !detail.is_empty()
        && (query
            .strip_prefix(&title)
            .and_then(|tail| tail.strip_prefix(' '))
            == Some(&detail)
            || query
                .strip_prefix(&detail)
                .and_then(|tail| tail.strip_prefix(' '))
                == Some(&title))
    {
        return 115;
    }

    let title_words: Vec<_> = title.split_whitespace().collect();
    let detail_words: Vec<_> = detail
        .split_whitespace()
        .chain(album.split_whitespace())
        .collect();
    let title_hits = terms
        .iter()
        .filter(|term| title_words.contains(term))
        .count();
    let covered = terms
        .iter()
        .filter(|term| title_words.contains(term) || detail_words.contains(term))
        .count();
    if covered == terms.len() && title_hits != 0 {
        return if title_hits == terms.len() { 95 } else { 100 };
    }
    if title.starts_with(query) {
        return 88;
    }
    if terms
        .iter()
        .all(|term| title_words.iter().any(|word| word.starts_with(term)))
    {
        return 78;
    }
    if terms.iter().all(|term| {
        title_words
            .iter()
            .chain(&detail_words)
            .any(|word| word.starts_with(term))
    }) {
        return if title_hits != 0 { 72 } else { 58 };
    }
    let near_title = terms
        .iter()
        .any(|term| title_words.iter().any(|word| one_edit(term, word)));
    if near_title
        && terms.iter().all(|term| {
            title_words
                .iter()
                .chain(&detail_words)
                .any(|word| word.starts_with(term) || one_edit(term, word))
        })
    {
        return 65;
    }
    if title_hits != 0 { 45 } else { 0 }
}

// Check one insertion, deletion, substitution or adjacent transposition. Short
// tokens are kept literal so common names do not match unrelated songs.
fn one_edit(a: &str, b: &str) -> bool {
    let a: Vec<_> = a.chars().collect();
    let b: Vec<_> = b.chars().collect();
    if a.len() < 4 || a.len().abs_diff(b.len()) > 1 {
        return false;
    }
    let (short, long) = if a.len() <= b.len() {
        (&a, &b)
    } else {
        (&b, &a)
    };
    let Some(first) = short.iter().zip(long).position(|(x, y)| x != y) else {
        return short.len() != long.len();
    };
    if short.len() < long.len() {
        return short[first..] == long[first + 1..];
    }
    short[first + 1..] == long[first + 1..]
        || (first + 1 < short.len()
            && short[first] == long[first + 1]
            && short[first + 1] == long[first]
            && short[first + 2..] == long[first + 2..])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::Track;

    fn song(id: &str, title: &str, artist: &str) -> Item {
        Item::Song(Track {
            content: Default::default(),
            id: id.into(),
            title: title.into(),
            artist: artist.into(),
            album: None,
            artwork: None,
            duration_ms: None,
        })
    }

    #[test]
    fn exact_song_and_artist_outrank_provider_order_and_familiar_partial_hits() {
        let mut shelves = [
            Section {
                title: "First".into(),
                items: vec![song("remix", "Café Remix", "Ari")],
            },
            Section {
                title: "Second".into(),
                items: vec![song("other", "Café", "Other"), song("exact", "Café", "Ari")],
            },
        ];
        rank(
            &mut shelves,
            "ari cafe",
            &HashSet::from(["remix".to_owned()]),
            true,
        );
        assert_eq!(shelves[0].items[0].parts().0, "exact");
    }

    #[test]
    fn transpositions_match_and_local_history_only_breaks_relevant_ties() {
        assert!(one_edit("espersso", "espresso"));
        assert!(!one_edit("cat", "bat"));
        let mut shelves = [Section {
            title: "Songs".into(),
            items: vec![
                song("noise", "Blinding Lights", "Artist"),
                song("first", "Espresso", "Sabrina"),
                song("familiar", "Espresso", "Another Artist"),
            ],
        }];
        rank(
            &mut shelves,
            "espersso",
            &HashSet::from(["familiar".to_owned()]),
            false,
        );
        assert_eq!(shelves[0].items[0].parts().0, "familiar");
        assert_eq!(shelves[0].items[2].parts().0, "noise");
    }
}
