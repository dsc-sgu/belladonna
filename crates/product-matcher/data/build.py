"""Build the embedded catalogue from public sources only. See ../README.md."""

import ast
import csv
import hashlib
import io
import json
import re
import sys
import zipfile
from array import array
from collections import Counter, defaultdict
from functools import cache
from pathlib import Path

import pymorphy3

OUT = Path(__file__).parent
CSV_SHA256 = '5faec7b13826fb5f2cc851adcb6bf3356df43408d9298d6d1bc39f17d953c529'
MORPH = pymorphy3.MorphAnalyzer()


def clean(text):
    return ' '.join(re.findall('[а-яa-z0-9]+', text.lower().replace('ё', 'е')))


@cache
def parse(token):
    return MORPH.parse(token)[0]


def lemma(text):
    return ' '.join(parse(t).normal_form.replace('ё', 'е') if parse(t).tag.POS == 'NOUN'
                    else t for t in text.split())


def dictionary(repo, words):
    root = repo / 'receipt_parser'
    rules = {step.target.id: ast.literal_eval(step.value)
             for step in ast.parse((root / 'dicts.py').read_text(encoding='utf8')).body
             if isinstance(step, ast.AnnAssign)}

    def values(filename, column):
        with (root / 'data' / 'cleaned' / filename).open(encoding='utf8') as src:
            return {clean(row[column]) for row in csv.DictReader(src)}

    brands = values('brands_ru.csv', 'brand') | values('brands_en.csv', 'brand')
    for key in ['BRANDS', 'BRANDS_WITH_NUMBERS']:
        brands.update(map(clean, rules[key]))
    abbreviations = {clean(k): clean(v) for k, v in rules['PRODUCTS'].items()}
    abbreviations['смет'] = 'сметана'
    products = values('products.csv', 'product') | set(abbreviations.values())
    nouns = {}
    for word in sorted(words):
        if len(word) < 3:
            continue
        p = parse(word)
        if p.is_known and p.tag.POS == 'NOUN' and 'Name' not in p.tag and 'Surn' not in p.tag:
            nouns[word] = lemma(word)
    return dict(brands=sorted(brands - {''}), abbreviations=abbreviations,
                products={p: lemma(p) for p in products if p}, nouns=nouns)


# Category codes refer to nutritional composition, not to retail product kinds.
KINDS = {
    'соус соевый': 'соевый соус', 'масло подсолнечное': 'подсолнечное масло',
    'масло сладко сливочное': 'сливочное масло', 'масло сливочное': 'сливочное масло',
    'сырки': 'сырок', 'крабовые палочки': 'крабовые палочки',
    'морская капуста': 'морская капуста', 'куриные голени': 'голень',
    'филе индейки': 'филе индейки', 'макарон': 'макароны', 'чиабата': 'чиабатта',
    'пироженое': 'пирожное', 'пломбир': 'мороженое', 'помидоры': 'томат',
    'туалетная бумага': 'туалетная бумага', 'бумага туалетная': 'туалетная бумага',
    'перец черный': 'приправа', 'перец красный молотый': 'приправа',
    'перец душистый': 'приправа',
}


@cache
def kind(category):
    name = clean(category)
    if not name or name.startswith(('нераспознанные', 'несъедобное', 'другие')):
        return ''  # negative examples participate in the vote
    for prefix, value in KINDS.items():
        if name.startswith(prefix):
            return lemma(value)
    if name.startswith('масло '):
        return lemma(' '.join(name.split()[:2]))
    return lemma(name.split()[0])


def documents(archive):
    with zipfile.ZipFile(archive) as z:
        data = z.read('receipt_items.csv')
    if hashlib.sha256(data).hexdigest() != CSV_SHA256:
        raise ValueError('Expected receipt_items.csv from purchase-data v2')
    counts = defaultdict(Counter)
    for row in csv.DictReader(io.StringIO(data.decode('utf8'))):
        title = ' '.join(re.findall('[а-яa-z]{2,}', row['Название'].lower().replace('ё', 'е')))
        if title:
            counts[title][kind(row['Категория'])] += 1
    for title, labels in counts.items():
        best = labels.most_common(2)
        if len(best) == 1 or best[0][1] > best[1][1]:
            yield title, best[0][0]


def build(archive, repo):
    docs = list(documents(archive))
    classes = sorted({label for _, label in docs})
    ids = {label: i for i, label in enumerate(classes)}
    words = set()
    postings = defaultdict(lambda: array('I'))
    for i, (title, _) in enumerate(docs):
        words.update(title.split())
        grams = set()
        for word in title.split():
            text = '^' + word + '$'
            grams.update(text[j:j + 3] for j in range(len(word)))
        for gram in grams:
            postings[gram].append(i)
    # The metadata and the little-endian u32 lists use the same sorted trigram order.
    lengths = {}
    with (OUT / 'postings.bin').open('wb') as out:
        for gram, rows in sorted(postings.items()):
            if len(rows) < 2:
                continue
            assert rows.itemsize == 4
            if sys.byteorder == 'big':
                rows.byteswap()
            rows.tofile(out)
            lengths[gram] = len(rows)
    catalog = dict(dictionary=dictionary(repo, words), classes=classes,
                   labels=[ids[label] for _, label in docs], lengths=lengths)
    (OUT / 'catalog.json').write_text(json.dumps(catalog, sort_keys=True, ensure_ascii=False,
                                                separators=(',', ':')) + '\n', encoding='utf8')
    print(len(docs), 'documents,', len(classes), 'labels,', len(lengths), 'trigrams')


if __name__ == '__main__':
    build(Path(sys.argv[1]), Path(sys.argv[2]))
