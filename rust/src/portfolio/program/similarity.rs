//! Per-project retrieval programs. Fit from confirmed members on each board
//! read, so a removed, corrected or held-out task cannot keep voting.
use super::*;
type Vector = BTreeMap<String, f64>;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Recipe {
    grams: String,
    intent: u8,
    df: u8,
    k: u8,
    weights: [u8; 4],
    floor: u16,
    margin: u16,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Scorer {
    pub(super) recipe: Recipe,
    pub(super) concepts: BTreeMap<usize, String>,
}

impl Scorer {
    pub(super) fn valid(&self, n: usize) -> bool {
        let r = &self.recipe;
        matches!(r.grams.as_str(), "word" | "char" | "mixed")
            && r.intent <= 4
            && (1..=3).contains(&r.df)
            && (1..=5).contains(&r.k)
            && r.weights.iter().any(|w| *w > 0)
            && r.weights.iter().all(|w| *w <= 16)
            && r.floor <= 1000
            && r.margin <= 1000
            && self.concepts.len() <= 64
            && self.concepts.iter().all(|(i, v)| *i < n && valid_terms(v))
    }
}

fn add(dst: &mut Vector, src: &Vector, weight: f64) {
    if weight > 0. {
        for (term, v) in src {
            *dst.entry(term.clone()).or_default() += weight * v;
        }
    }
}

fn unit(mut v: Vector) -> Vector {
    let length = v.values().map(|x| x * x).sum::<f64>().sqrt();
    if length > 0. {
        for x in v.values_mut() {
            *x /= length;
        }
    }
    v
}

fn dot(a: &Vector, b: &Vector) -> f64 {
    a.iter().filter_map(|(k, x)| b.get(k).map(|v| v * x)).sum()
}

impl Recipe {
    fn terms(&self, text: &str, limit: usize) -> Vector {
        let mut v = Vector::new();
        let text = text.chars().take(limit).collect::<String>().to_lowercase();
        for token in text.split(|x: char| !x.is_alphabetic()) {
            let chars: Vec<_> = token.chars().collect();
            if chars.len() < 2 {
                continue;
            }
            if self.grams != "char" {
                v.insert(format!("w{token}"), 1.);
            }
            if self.grams != "word" || !token.is_ascii() {
                for w in [2, 3, 4] {
                    for part in chars.windows(w) {
                        v.insert(part.iter().collect(), 1.);
                    }
                }
            }
        }
        unit(v)
    }

    fn features(&self, t: &Task) -> Vector {
        let mut v = self.terms(&t.title, 512);
        if self.intent != 0 {
            add(
                &mut v,
                &self.terms(&t.goal, 4096),
                f64::from(self.intent) / 4.,
            );
        }
        v
    }
}

struct Class {
    to: usize,
    description: Vector,
    centroid: Vector,
    members: Vec<Vector>,
}

struct Model {
    idf: Vector,
    classes: Vec<Class>,
}

fn encode(mut v: Vector, idf: &Vector) -> Vector {
    v.retain(|k, x| {
        let Some(f) = idf.get(k) else { return false };
        *x *= f;
        true
    });
    unit(v)
}

pub(in crate::portfolio) struct Index {
    recipe: Recipe,
    models: BTreeMap<String, Model>,
}

impl Index {
    pub(in crate::portfolio) fn fit(pool: &Pool, saved: &Value, gs: &[&Value]) -> Option<Self> {
        let active = &saved["goal_program"]["active"];
        let scorer: Scorer = serde_json::from_value(active.get("scorer")?.clone()).ok()?;
        if !scorer.valid(gs.len()) || active["catalog"] != catalog(gs) {
            return None;
        }
        let recipe = scorer.recipe;
        let mut rows = BTreeMap::<_, Vec<_>>::new();
        for c in cases(pool, saved, gs) {
            rows.entry(project(c.task))
                .or_default()
                .push((c.to, recipe.features(c.task)));
        }
        let mut models = BTreeMap::new();
        for (name, examples) in rows {
            let mut df = BTreeMap::<String, usize>::new();
            for (_, v) in &examples {
                for x in v.keys() {
                    *df.entry(x.clone()).or_default() += 1;
                }
            }
            let mut descriptions = BTreeMap::new();
            for (i, g) in gs.iter().enumerate().filter(|(_, g)| g["project"] == name) {
                let mut words = recipe.terms(g["goal"].as_str().unwrap_or_default(), 512);
                if let Some(concepts) = scorer.concepts.get(&i) {
                    add(&mut words, &recipe.terms(concepts, 512), 1.);
                }
                for term in words.keys() {
                    df.entry(term.clone()).or_default();
                }
                descriptions.insert(i, words);
            }
            let idf = df
                .into_iter()
                .filter(|(k, count)| {
                    *count >= usize::from(recipe.df)
                        || descriptions.values().any(|v| v.contains_key(k))
                })
                .map(|(term, n)| {
                    (
                        term,
                        1. + ((examples.len() + 1) as f64 / (n + 1) as f64).ln(),
                    )
                })
                .collect();
            let mut groups: BTreeMap<_, Vec<_>> = BTreeMap::new();
            for (i, raw) in examples {
                groups.entry(i).or_default().push(encode(raw, &idf));
            }
            let mut classes = vec![];
            for (to, v) in descriptions {
                let members = groups.remove(&to).unwrap_or_default();
                let mut center = Vector::new();
                for row in &members {
                    add(&mut center, row, 1.);
                }
                classes.push(Class {
                    to,
                    description: encode(v, &idf),
                    centroid: unit(center),
                    members,
                });
            }
            models.insert(name.to_owned(), Model { idf, classes });
        }
        Some(Self { recipe, models })
    }

    pub(in crate::portfolio) fn predict(&self, t: &Task, gs: &[&Value]) -> Option<(usize, Value)> {
        let r = &self.recipe;
        let m = self.models.get(project(t))?;
        let q = encode(r.features(t), &m.idf);
        let mut scores = vec![];
        let sum = m.classes.iter().map(|c| dot(&q, &c.centroid)).sum::<f64>();
        let title = deliverable(t);
        for c in &m.classes {
            if gs[c.to]["rules"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .filter_map(|s| s.strip_prefix('!'))
                .any(|s| keyword_match(&title, s))
            {
                continue;
            }
            let mut near: Vec<_> = c.members.iter().map(|v| dot(&q, v)).collect();
            near.sort_by(|a, b| b.total_cmp(a));
            near.truncate(usize::from(r.k));
            let center = dot(&q, &c.centroid);
            let parts = [
                dot(&q, &c.description),
                center,
                near.iter().sum::<f64>() / near.len().max(1) as f64,
                center - (sum - center) / (m.classes.len() - 1).max(1) as f64,
            ];
            let score = parts
                .iter()
                .zip(r.weights)
                .map(|(v, w)| v * f64::from(w))
                .sum::<f64>()
                / f64::from(r.weights.iter().sum::<u8>());
            scores.push((score, c.to, parts));
        }
        scores.sort_by(|a, b| b.0.total_cmp(&a.0));
        let &(top, to, parts) = scores.first()?;
        let gap = top - scores.get(1).map_or(0., |v| v.0.max(0.));
        if top * 1000. <= f64::from(r.floor) || gap * 1000. <= f64::from(r.margin) {
            return None;
        }
        Some((
            to,
            json!({"goal":gs[to]["goal"],"score":top,"margin":gap,"components":parts}),
        ))
    }
}
