//! Локальная группировка товарных наименований, без сведений о чеке и платеже.
mod dictionary;
mod retrieval;

use dictionary::Dictionary;
use retrieval::Index;
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

/// Названия могут отличаться друг от друга. Группировать нужно по **паре**.
/// Ключ относится к версии справочника, не является постоянным идентификатором SKU.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub struct ProductKey {
    pub dictionary: &'static str,
    pub retrieval: &'static str,
}

#[derive(Deserialize)]
struct Catalog {
    dictionary: Dictionary,
    classes: Vec<String>,
    labels: Vec<u16>,
    lengths: std::collections::BTreeMap<String, u32>,
}

static MATCHER: LazyLock<(Dictionary, Index)> = LazyLock::new(|| {
    let Catalog {
        dictionary,
        classes,
        labels,
        lengths,
    } = serde_json::from_str(include_str!("../data/catalog.json"))
        .expect("catalog.json is generated and tested with postings.bin");
    (dictionary, Index::new(classes, labels, lengths))
});

/// Возвращает ключ только при наличии обоих ответов. Два `None` не означают сходства.
///
/// ```
/// let a = product_matcher::identify("Сметана 15% 300 г").unwrap();
/// let b = product_matcher::identify("СМЕТАНА 20% 200г").unwrap();
/// assert_eq!(a, b);
/// ```
#[must_use]
pub fn identify(title: &str) -> Option<ProductKey> {
    let text = title.to_lowercase().replace('ё', "е");
    let (dictionary, index) = &*MATCHER;
    Some(ProductKey {
        dictionary: dictionary.lookup(&text)?,
        retrieval: index.lookup(&text)?,
    })
}

fn letter(c: char) -> bool {
    c.is_ascii_lowercase() || ('а'..='я').contains(&c)
}

#[cfg(test)]
mod tests {
    use super::{MATCHER, ProductKey, identify};

    #[test]
    fn brand_abbreviation_and_packaging_do_not_split_sour_cream() {
        let group = ProductKey {
            dictionary: "сметана",
            retrieval: "сметана",
        };
        for name in [
            "Сметана 20% 200г",
            "СМЕТ.ПРОСТОКВ.15% 300Г",
            "Сметана Простоквашино",
        ] {
            assert_eq!(identify(name), Some(group));
        }
    }

    #[test]
    fn agreement_is_between_pairs_not_between_labels() {
        let key = identify("Яйцо куриное C1").unwrap();
        assert_ne!(key.dictionary, key.retrieval);
        assert_eq!(Some(key), identify("ЯЙЦО КУРИНОЕ С0"));
    }

    #[test]
    fn culinary_oils_remain_distinct() {
        let butter = identify("Масло сливочное 82%").unwrap();
        let oil = identify("Масло подсолнечное").unwrap();
        assert_ne!(butter.retrieval, oil.retrieval);
    }

    #[test]
    fn weak_or_non_food_matches_are_not_groups() {
        for name in [
            "",
            " --- ",
            "123",
            "Доставка",
            "Гель для стирки",
            "тест",
            "Чайник",
        ] {
            assert_eq!(identify(name), None, "{name}");
        }
    }

    #[test]
    fn dictionary_prefers_long_phrases_and_falls_back_to_known_nouns() {
        let dictionary = &MATCHER.0;
        assert_eq!(
            dictionary.lookup("масло сливочное"),
            Some("масло сливочное")
        );
        assert_eq!(dictionary.lookup("сметаны"), Some("сметана"));
    }
}
