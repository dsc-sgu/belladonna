use serde::Deserialize;
use std::collections::{HashMap, HashSet};

#[derive(Deserialize)]
pub(super) struct Dictionary {
    brands: HashSet<String>,
    abbreviations: HashMap<String, String>,
    products: HashMap<String, String>,
    nouns: HashMap<String, String>,
}

// Первое в строке совпадение; при общем начале предпочитаем более длинную фразу.
fn phrases(words: &[&str]) -> impl Iterator<Item = (std::ops::Range<usize>, String)> {
    (0..words.len()).flat_map(move |start| {
        (start + 1..=words.len().min(start + 3))
            .rev()
            .map(move |end| (start..end, words[start..end].join(" ")))
    })
}

impl Dictionary {
    pub(super) fn lookup(&self, text: &str) -> Option<&str> {
        let mut words: Vec<_> = text
            .split(|c: char| !super::letter(c) && !c.is_ascii_digit())
            .filter(|w| !w.is_empty())
            .collect();
        let brand = phrases(&words).find(|(_, key)| self.brands.contains(key));
        if let Some((range, _)) = brand {
            words.drain(range);
        }
        for word in &mut words {
            if let Some(expanded) = self.abbreviations.get(*word) {
                *word = expanded;
            }
        }
        phrases(&words)
            .find_map(|(_, key)| {
                let product = self.abbreviations.get(&key).unwrap_or(&key);
                self.products.get(product)
            })
            .or_else(|| words.iter().find_map(|word| self.nouns.get(*word)))
            .map(String::as_str)
    }
}
