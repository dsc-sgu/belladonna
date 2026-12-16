use std::collections::{BTreeMap, BTreeSet, HashMap};

const K: usize = 5;
// Не принимаем совпадения, основанные лишь на нескольких общих фрагментах.
const MIN_SIMILARITY: f64 = 0.4;

fn idf(count: u32, frequency: u32) -> f64 {
    1.0 + ((1.0 + f64::from(count)) / (1.0 + f64::from(frequency))).ln()
}

fn trigrams(text: &str) -> BTreeSet<String> {
    let mut result = BTreeSet::new();
    for word in text
        .split(|c| !super::letter(c))
        .filter(|w| w.chars().nth(1).is_some())
    {
        let letters: Vec<_> = format!("^{word}$").chars().collect();
        result.extend(letters.windows(3).map(|g| g.iter().collect::<String>()));
    }
    result
}

struct Posting {
    weight: f64,
    rows: &'static [[u8; 4]],
}

impl Posting {
    fn rows(&self) -> impl Iterator<Item = usize> {
        self.rows.iter().map(|&id| u32::from_le_bytes(id) as usize)
    }
}

pub(super) struct Index {
    classes: Vec<String>,
    labels: Vec<u16>,
    grams: HashMap<String, Posting>,
    norms: Vec<f64>,
    unseen_weight: f64,
}

impl Index {
    pub(super) fn new(
        classes: Vec<String>,
        labels: Vec<u16>,
        lengths: BTreeMap<String, u32>,
    ) -> Self {
        let (mut rows, rest) = include_bytes!("../data/postings.bin").as_chunks::<4>();
        assert_eq!(rest.len(), 0);
        let mut norms = vec![0.0; labels.len()];
        let mut grams = HashMap::with_capacity(lengths.len());
        let count = u32::try_from(labels.len()).expect("catalog row ids fit in u32");
        for (gram, freq) in lengths {
            let (ids, tail) = rows.split_at(freq as usize);
            rows = tail;
            let weight = idf(count, freq);
            let posting = Posting { weight, rows: ids };
            for id in posting.rows() {
                norms[id] += weight;
            }
            grams.insert(gram, posting);
        }
        assert_eq!(rows.len(), 0);
        for norm in &mut norms {
            *norm = norm.sqrt();
        }
        Self {
            classes,
            labels,
            grams,
            norms,
            unseen_weight: idf(count, 2),
        }
    }

    pub(super) fn lookup(&self, text: &str) -> Option<&str> {
        let mut scores = vec![0.0; self.labels.len()];
        let mut candidates = Vec::new();
        let mut weight = 0.0;
        for gram in trigrams(text) {
            if let Some(posting) = self.grams.get(&gram) {
                weight += posting.weight;
                for id in posting.rows() {
                    if scores[id] == 0.0 {
                        candidates.push(id);
                    }
                    scores[id] += posting.weight;
                }
            } else {
                weight += self.unseen_weight;
            }
        }
        let norm = weight.sqrt();
        candidates.retain(|&id| {
            scores[id] /= self.norms[id] * norm;
            scores[id] >= MIN_SIMILARITY
        });
        let order = |&a: &usize, &b: &usize| scores[b].total_cmp(&scores[a]).then(a.cmp(&b));
        if candidates.len() > K {
            candidates.select_nth_unstable_by(K, order);
            candidates.truncate(K);
        }
        candidates.sort_unstable_by(order);
        let label = vote(
            candidates
                .into_iter()
                .map(|id| (self.labels[id], scores[id])),
        )?;
        let class = &self.classes[usize::from(label)];
        (!class.is_empty()).then_some(class)
    }
}

fn vote(neighbors: impl Iterator<Item = (u16, f64)>) -> Option<u16> {
    let mut votes = BTreeMap::new();
    for (label, score) in neighbors {
        *votes.entry(label).or_insert(0.0) += score.powi(3);
    }
    // Простого первого места мало: у победителя должно быть больше половины веса.
    let total: f64 = votes.values().sum();
    votes
        .into_iter()
        .find_map(|(label, weight)| (weight > total / 2.0).then_some(label))
}

#[cfg(test)]
mod tests {
    use super::{trigrams, vote};

    #[test]
    fn grams_are_unique_and_do_not_cross_word_boundaries() {
        let grams = trigrams("сыр сыр 250г С1");
        assert_eq!(grams.into_iter().collect::<Vec<_>>(), ["^сы", "сыр", "ыр$"]);
    }

    #[test]
    fn vote_requires_a_weighted_majority() {
        assert_eq!(vote([(1, 0.5), (2, 0.5)].into_iter()), None);
        assert_eq!(vote([(1, 0.6), (2, 0.5), (3, 0.5)].into_iter()), None);
        assert_eq!(vote([(1, 0.8), (2, 0.5), (2, 0.5)].into_iter()), Some(1));
    }
}
