//! Read-only scene graph. The story file also contains synthetic jumps, so
//! only actual Choice instructions are menus. Never pump the live director.
use super::{ChoiceOption, Director, Step, compare};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

#[derive(Default)]
pub struct Stop<'a> {
    pub message: &'a str,
    pub date: &'a str,
    /// The consumed cursor, just like Director::cursor at a choice gate.
    pub gate: Option<usize>,
    pub options: &'a [ChoiceOption],
    /// (answer number, index in the returned list). Several destinations
    /// can share an answer if flags from earlier chapters affect the route.
    pub exits: Vec<(Option<usize>, usize)>,
}

impl Director {
    pub fn scene_outline(&self, titles: &HashMap<String, String>) -> Vec<Stop<'_>> {
        outline(&self.score.steps, titles, &self.score.persistent_flags)
    }
}

// The book uses small, non-negative counters and boolean flags. Keep
// their possible values inline to make widening at a join inexpensive.
// Reserve one bit for other values. An unknown test keeps both exits.
type Domain = u64;
const OTHER: Domain = 1 << 63;
fn bit(value: i32) -> Domain {
    if (0..63).contains(&value) {
        1 << value
    } else {
        OTHER
    }
}
fn bits(mut set: Domain) -> impl Iterator<Item = i32> {
    std::iter::from_fn(move || {
        if set == 0 {
            return None;
        }
        let value = set.trailing_zeros();
        set &= set - 1;
        Some(value as i32)
    })
}

#[derive(Clone, Default)]
struct Path<'a> {
    pc: usize,
    returns: Vec<usize>,
    flags: Vec<Domain>,
    message: &'a str,
    source: Option<usize>,
    back_edges: HashSet<usize>,
    answer: Option<usize>,
}

fn outline<'a>(
    steps: &'a [Step],
    titles: &HashMap<String, String>,
    persistent: &[String],
) -> Vec<Stop<'a>> {
    let mut stops = BTreeMap::new();
    let mut date = "";
    let mut vars = HashMap::new();
    let mut initial = Path::default();
    for (pc, step) in steps.iter().enumerate() {
        match step {
            Step::Chapter { date: name } => date = name.split('·').next().unwrap_or("").trim(),
            Step::Message { node_id, .. } if titles.contains_key(node_id) => {
                stops.insert(
                    pc,
                    Stop {
                        message: node_id,
                        date,
                        ..Stop::default()
                    },
                );
            }
            Step::Choice { options, .. } => {
                stops.insert(
                    pc,
                    Stop {
                        gate: Some(pc + 1),
                        options,
                        date,
                        ..Stop::default()
                    },
                );
            }
            Step::Branch { left, .. } => {
                if let Some(var) = left.variable.as_deref() {
                    vars.entry(var).or_insert_with(|| {
                        let i = initial.flags.len();
                        initial.flags.push(if persistent.iter().any(|p| p == var) {
                            bit(0) | bit(1)
                        } else {
                            bit(0)
                        });
                        i
                    });
                }
            }
            _ => {}
        }
    }
    let mut work = vec![initial];
    let mut expanded: HashMap<_, Vec<Domain>> = HashMap::new();
    let mut edges = BTreeSet::new();
    while let Some(mut path) = work.pop() {
        // Follow instructions only to the next scene or menu. Carry return
        // addresses across scene boundaries, including shared chat routines.
        while let Some(step) = steps.get(path.pc) {
            let pc = path.pc;
            path.pc += 1;
            if let Step::Message { node_id, .. } = step {
                path.message = node_id;
            }
            if let Some(stop) = stops.get_mut(&pc) {
                if let Some(source) = path.source {
                    edges.insert((source, path.answer, pc));
                }
                // Merge possible values per flag instead of enumerating the
                // product of unrelated choices over the entire story.
                let key = (pc, path.returns.clone());
                if let Some(known) = expanded.get_mut(&key) {
                    let mut changed = false;
                    for (new, old) in path.flags.iter_mut().zip(known) {
                        *new |= *old;
                        changed |= *new != *old;
                        *old = *new;
                    }
                    if !changed {
                        break;
                    }
                } else {
                    expanded.insert(key, path.flags.clone());
                }
                if stop.gate.is_some() && stop.message.is_empty() {
                    stop.message = path.message;
                }
                path.source = Some(pc);
                path.answer = None;
                path.back_edges.clear();
            }
            match step {
                Step::Choice { variable, options } => {
                    for j in (0..options.len()).rev() {
                        let mut exit = path.clone();
                        exit.answer = Some(j);
                        if let Some(&i) = vars.get(variable.as_str()) {
                            exit.flags[i] = bit(j as i32);
                        }
                        work.push(exit);
                    }
                    break;
                }
                Step::Assign { variable, value } => {
                    if let Some(&i) = vars.get(variable.as_str()) {
                        path.flags[i] = if let Some(source) = value.variable.as_deref() {
                            vars.get(source).map_or(OTHER, |&j| {
                                let set = path.flags[j];
                                bits(set & !OTHER).fold(set & OTHER, |out, v| {
                                    out | bit(v.saturating_add(value.offset))
                                })
                            })
                        } else {
                            bit(value.literal.unwrap_or(0).saturating_add(value.offset))
                        };
                    }
                }
                Step::Branch {
                    left,
                    op,
                    right,
                    false_target,
                } => {
                    let mut other = path.clone();
                    other.pc = *false_target;
                    if other.pc <= pc && !other.back_edges.insert(pc) {
                        continue;
                    }
                    if let (Some(var), Some(n)) = (left.variable.as_deref(), right.literal)
                        && let Some(&i) = vars.get(var)
                    {
                        // Restrict both sides of a chain of tests. In particular,
                        // the notebook has several mutually exclusive menus.
                        let set = path.flags[i];
                        let mut yes = set & OTHER;
                        let mut no = yes;
                        for v in bits(set & !OTHER) {
                            if compare(v.saturating_add(left.offset), op, n) {
                                yes |= bit(v);
                            } else {
                                no |= bit(v);
                            }
                        }
                        if no != 0 {
                            other.flags[i] = no;
                            work.push(other);
                        }
                        if yes == 0 {
                            break;
                        }
                        path.flags[i] = yes;
                    } else {
                        work.push(other);
                    }
                }
                Step::Goto { target } => {
                    if *target <= pc && !path.back_edges.insert(pc) {
                        break;
                    }
                    path.pc = *target;
                }
                Step::Call {
                    target: Some(target),
                } => {
                    if path.returns.contains(&path.pc) {
                        break;
                    }
                    path.returns.push(path.pc);
                    path.pc = *target;
                }
                Step::Return {} => {
                    let Some(ret) = path.returns.pop() else {
                        break;
                    };
                    path.pc = ret;
                }
                _ => {}
            }
        }
    }

    // A scene immediately followed by its own menu is a single card.
    // A submenu or a set of different guarded menus stays addressable by PC.
    let mut unique = HashMap::new();
    for &(p, _, q) in &edges {
        unique.entry(p).and_modify(|v| *v = None).or_insert(Some(q));
    }
    let mut alias = HashMap::new();
    for (p, q) in unique {
        if let Some(q) = q
            && stops[&p].gate.is_none()
            && stops[&q].gate.is_some()
            && stops[&p].message == stops[&q].message
        {
            alias.insert(q, p);
        }
    }
    for (&q, &p) in &alias {
        let menu = stops.remove(&q).unwrap();
        stops.insert(p, menu);
    }
    let mut index: HashMap<_, _> = stops.keys().enumerate().map(|(i, &k)| (k, i)).collect();
    for (q, p) in alias {
        index.insert(q, index[&p]);
    }
    let mut result: Vec<_> = stops.into_values().collect();
    for (p, answer, q) in edges {
        let (i, j) = (index[&p], index[&q]);
        if i != j || answer.is_some() {
            result[i].exits.push((answer, j));
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[test]
    #[ignore = "requires local Tomoyo After chapter data"]
    fn book_graph_preserves_choices_joins_and_cross_day_flags() {
        #[derive(Deserialize)]
        struct Catalog {
            scenes: Vec<Entry>,
        }
        #[derive(Deserialize)]
        struct Entry {
            entry_message: String,
            title: String,
        }
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/tomoyo-after");
        let catalog: Catalog =
            serde_json::from_slice(&std::fs::read(root.join("scenes.json")).unwrap()).unwrap();
        let score: super::super::Score =
            serde_json::from_slice(&std::fs::read(root.join("stage.json")).unwrap()).unwrap();
        let titles: HashMap<_, _> = catalog
            .scenes
            .into_iter()
            .map(|s| (s.entry_message, s.title))
            .collect();
        let graph = outline(&score.steps, &titles, &score.persistent_flags);
        let mut seen = HashSet::new();
        let mut todo = vec![0];
        while let Some(i) = todo.pop() {
            if seen.insert(i) {
                todo.extend(graph[i].exits.iter().map(|e| e.1));
            }
        }
        assert_eq!(seen.len(), graph.len());
        let ids: HashSet<_> = graph.iter().map(|s| s.message).collect();
        assert!(titles.keys().all(|k| ids.contains(k.as_str())));
        assert_eq!(
            graph.iter().filter(|s| s.gate.is_some()).count(),
            score
                .steps
                .iter()
                .filter(|s| matches!(s, Step::Choice { .. }))
                .count()
        );
        for stop in &graph {
            assert!(!stop.message.is_empty() && !stop.date.is_empty());
            for j in 0..stop.options.len() {
                assert!(stop.exits.iter().any(|e| e.0 == Some(j)));
            }
        }
        let scene = |id: &str| graph.iter().position(|s| s.message == id).unwrap();
        let first = &graph[scene("ta0628.e001182")];
        for (j, id) in ["ta0628.e001210", "ta0628.e001395", "ta0628.e001752"]
            .iter()
            .enumerate()
        {
            assert!(first.exits.contains(&(Some(j), scene(id))));
            assert_eq!(graph[scene(id)].exits, [(None, scene("ta0628.e002325"))]);
        }
        assert_eq!(
            graph[scene("ta0710.e002580")].exits,
            [(None, scene("ta0711.e000181"))]
        );
        assert_eq!(
            graph[scene("ta1710.e001692")].exits,
            [(None, scene("ta0711.e000091"))]
        );
        let talk = scene("ta0714.e002337");
        let submenu = graph[talk].exits[0].1;
        assert_ne!(submenu, talk);
        assert_eq!(graph[submenu].message, graph[talk].message);
        assert_eq!(graph[submenu].options.len(), 3);
        assert!(graph[submenu].exits.iter().all(|e| e.1 == talk));
        assert_eq!(graph[scene("ta0716.e002449")].exits.len(), 3);
    }
}
