//! Pure, bounded analysis after a separate content approval. No file/network
//! access or execution. Only numeric references leave the parser.
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, PartialEq, Eq)]
pub struct Dependency {
    pub graph: usize,
    pub node: u64,
    /// Index into the caller's authorized inventory. Empty means missing.
    pub candidates: Vec<usize>,
    pub downstream: Vec<u64>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Problem {
    Invalid,
    Limit,
}

fn number(v: &Value) -> Result<u64, Problem> {
    v.as_u64()
        .or_else(|| v.as_str()?.parse().ok())
        .ok_or(Problem::Invalid)
}
fn model_name(s: &str) -> Option<String> {
    let leaf = s.rsplit(['/', '\\']).next()?;
    if leaf.is_empty()
        || leaf.len() > 220
        || leaf.chars().any(char::is_control)
        || crate::scan::private(leaf)
    {
        return None;
    }
    let name = leaf.to_lowercase();
    let ext = name.rsplit_once('.')?.1;
    matches!(
        ext,
        "safetensors" | "gguf" | "ckpt" | "onnx" | "pt" | "pth" | "sft" | "ggml" | "bin"
    )
    .then_some(name)
}
fn names(v: &Value, out: &mut BTreeSet<String>) {
    match v {
        Value::String(s) => {
            if let Some(name) = model_name(s) {
                out.insert(name);
            }
        }
        Value::Array(values) => {
            for x in values {
                names(x, out)
            }
        }
        Value::Object(map) => {
            for (k, x) in map {
                if !matches!(
                    k.as_str(),
                    "prompt"
                        | "text"
                        | "notes"
                        | "title"
                        | "description"
                        | "negative_prompt"
                        | "positive_prompt"
                ) {
                    names(x, out)
                }
            }
        }
        _ => {}
    }
}
/// A malformed document never yields partial links. Analyze documents
/// separately so a broken sibling cannot erase evidence for a valid graph.
pub fn dependencies(bytes: &[u8], inventory: &[&str]) -> Result<Vec<Dependency>, Problem> {
    if bytes.len() >= 16 * 1024 * 1024 || inventory.len() > 32768 {
        return Err(Problem::Limit);
    }
    let bytes = bytes.strip_prefix(&[239, 187, 191]).unwrap_or(bytes);
    crate::unique::check(bytes).map_err(|_| Problem::Invalid)?;
    let doc: Value = serde_json::from_slice(bytes).map_err(|_| Problem::Invalid)?;
    let mut index = BTreeMap::<String, Vec<usize>>::new();
    for (i, p) in inventory.iter().enumerate() {
        let original = p
            .strip_suffix(".wumode-vault-disabled")
            .or_else(|| p.strip_suffix(".witchup-vault-disabled"))
            .or_else(|| p.strip_suffix(".disksense-disabled"))
            .unwrap_or(p);
        if let Some(name) = model_name(original) {
            index.entry(name).or_default().push(i);
        }
    }
    let mut result = Vec::new();
    let mut pending = vec![&doc];
    let mut budget = 1_000_000usize;
    let mut graph = 0;
    while let Some(obj) = pending.pop() {
        let map = obj.as_object().ok_or(Problem::Invalid)?;
        for k in ["workflow", "prompt"] {
            if let Some(v) = map.get(k).filter(|v| v.is_object()) {
                pending.push(v)
            }
        }
        if let Some(sub) = obj.pointer("/definitions/subgraphs") {
            pending.extend(sub.as_array().ok_or(Problem::Invalid)?.iter().rev())
        }
        if pending.len() + graph > 256 {
            return Err(Problem::Limit);
        }
        let mut nodes = BTreeMap::<u64, BTreeSet<String>>::new();
        let mut edges = BTreeMap::<u64, BTreeSet<u64>>::new();
        if let Some(list) = map.get("nodes") {
            for n in list.as_array().ok_or(Problem::Invalid)? {
                let id = number(&n["id"])?;
                if nodes.contains_key(&id) {
                    return Err(Problem::Invalid);
                }
                let refs = nodes.entry(id).or_default();
                names(&n["widgets_values"], refs);
                names(&n["inputs"], refs);
            }
            if let Some(links) = map.get("links") {
                for link in links.as_array().ok_or(Problem::Invalid)? {
                    let (a, b) = if link.is_array() {
                        (number(&link[1])?, number(&link[3])?)
                    } else {
                        (number(&link["origin_id"])?, number(&link["target_id"])?)
                    };
                    if !nodes.contains_key(&a) || !nodes.contains_key(&b) {
                        return Err(Problem::Invalid);
                    }
                    edges.entry(a).or_default().insert(b);
                }
            }
        } else {
            for (key, n) in map {
                if n.get("class_type").is_none() {
                    continue;
                }
                let id = key.parse().map_err(|_| Problem::Invalid)?;
                if nodes.contains_key(&id) {
                    return Err(Problem::Invalid);
                }
                let refs = nodes.entry(id).or_default();
                if let Some(input) = n.get("inputs") {
                    names(input, refs);
                    for v in input.as_object().ok_or(Problem::Invalid)?.values() {
                        if let Some(link) = v.as_array().filter(|l| l.len() == 2)
                            && let Ok(a) = number(&link[0])
                            && map.contains_key(&a.to_string())
                        {
                            edges.entry(a).or_default().insert(id);
                        }
                    }
                }
            }
        }
        if nodes.len() > 4096 {
            return Err(Problem::Limit);
        }
        for (&id, refs) in nodes.iter().filter(|(_, r)| !r.is_empty()) {
            let mut seen = BTreeSet::new();
            let mut todo = vec![id];
            while let Some(n) = todo.pop() {
                budget = budget.checked_sub(1).ok_or(Problem::Limit)?;
                if seen.insert(n)
                    && let Some(next) = edges.get(&n)
                {
                    todo.extend(next);
                }
            }
            seen.remove(&id);
            for name in refs {
                let matches = index.get(name).map_or(&[][..], Vec::as_slice);
                budget = budget
                    .checked_sub(1 + matches.len() + seen.len())
                    .ok_or(Problem::Limit)?;
                result.push(Dependency {
                    graph,
                    node: id,
                    candidates: matches.to_vec(),
                    downstream: seen.iter().copied().collect(),
                });
            }
        }
        graph += 1;
    }
    if result.is_empty()
        && graph == 1
        && doc.get("nodes").is_none()
        && !doc
            .as_object()
            .is_some_and(|m| m.values().any(|v| v.get("class_type").is_some()))
    {
        return Err(Problem::Invalid);
    }
    Ok(result)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keep_ambiguity_and_missing_without_echoing_file_content() {
        let input=br#"{"1":{"class_type":"Loader","inputs":{"model":"a/demo.gguf"}},"2":{"class_type":"Sampler","inputs":{"source":["1",0],"text":"ignore.pt"}},"3":{"class_type":"Decoder","inputs":{"model":"missing.pt"}}}"#;
        let links = dependencies(input, &["a/demo.gguf", "b/demo.gguf"]).unwrap();
        assert_eq!(links.len(), 2);
        assert_eq!(
            (
                links[0].node,
                links[0].candidates.as_slice(),
                links[0].downstream.as_slice()
            ),
            (1, &[0, 1][..], &[2][..])
        );
        assert_eq!(links[1].node, 3);
        assert!(links[1].candidates.is_empty());
        assert_eq!(dependencies(b"{", &[]), Err(Problem::Invalid));
        assert_eq!(
            dependencies(br#"{"nodes":[],"nodes":[]}"#, &[]),
            Err(Problem::Invalid)
        );
    }
    #[test]
    fn cyclic_embedded_graph_keeps_node_scope() {
        let graph=br#"{"workflow":{"nodes":[{"id":1,"widgets_values":["A.PT"]},{"id":2}],"links":[[0,1,0,2],{"origin_id":2,"target_id":1}]}}"#;
        let links = dependencies(graph, &["a.pt.disksense-disabled"]).unwrap();
        assert_eq!(links[0].downstream, [2]);
        assert_eq!(links[0].candidates, [0]);
        assert_eq!(
            dependencies(br#"{"nodes":[{"id":1},{"id":1}]}"#, &[]),
            Err(Problem::Invalid)
        );
    }
}
