//! Data types and pure wildcard matching for `sunrise-perms`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub const DEFAULT_GROUP: &str = "default";

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermNode {
    pub node: String,
    #[serde(default = "default_true")]
    pub value: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub world: Option<String>,
}

impl PermNode {
    #[must_use]
    pub fn new(node: impl Into<String>, value: bool, world: Option<String>) -> Self {
        Self {
            node: node.into(),
            value,
            world,
        }
    }

    #[must_use]
    pub fn matches(&self, requested: &str, world: Option<&str>) -> bool {
        if let Some(scoped) = &self.world {
            let matches_world = world.is_some_and(|w| w.eq_ignore_ascii_case(scoped));
            if !matches_world {
                return false;
            }
        }
        wildcard_matches(&self.node, requested)
    }

    #[must_use]
    pub fn same_target(&self, node: &str, world: Option<&str>) -> bool {
        self.node == node && self.world.as_deref() == world
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Group {
    pub name: String,
    pub weight: i32,
    pub parents: Vec<String>,
    pub permissions: Vec<PermNode>,
    pub prefix: Option<String>,
    pub suffix: Option<String>,
    pub meta: BTreeMap<String, String>,
}

impl Group {
    #[must_use]
    pub fn new(name: impl Into<String>, weight: i32) -> Self {
        Self {
            name: name.into(),
            weight,
            ..Self::default()
        }
    }

    #[must_use]
    pub fn is_default(&self) -> bool {
        self.name == DEFAULT_GROUP
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct User {
    pub id: String,
    pub username: String,
    pub primary_group: Option<String>,
    pub parents: Vec<String>,
    pub permissions: Vec<PermNode>,
    pub meta: BTreeMap<String, String>,
}

impl User {
    #[must_use]
    pub fn new(id: impl Into<String>, username: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            username: username.into(),
            primary_group: Some(DEFAULT_GROUP.to_owned()),
            parents: Vec::new(),
            permissions: Vec::new(),
            meta: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PermsState {
    pub groups: BTreeMap<String, Group>,
    pub users: BTreeMap<String, User>,
    pub usernames: BTreeMap<String, String>,
}

impl Default for PermsState {
    fn default() -> Self {
        let mut state = Self {
            groups: BTreeMap::new(),
            users: BTreeMap::new(),
            usernames: BTreeMap::new(),
        };
        state.ensure_default_group();
        state
    }
}

impl PermsState {
    pub fn ensure_default_group(&mut self) {
        self.groups
            .entry(DEFAULT_GROUP.to_owned())
            .or_insert_with(|| Group::new(DEFAULT_GROUP, 0));
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct NodeRank {
    pub exact: bool,
    pub specificity: usize,
    pub world_scoped: bool,
    pub negative: bool,
}

#[must_use]
pub fn wildcard_matches(pattern: &str, node: &str) -> bool {
    if pattern == "*" {
        return !node.is_empty();
    }
    let pattern_segments: Vec<&str> = pattern.split('.').collect();
    let node_segments: Vec<&str> = node.split('.').collect();
    segments_match(&pattern_segments, &node_segments)
}

fn segments_match(pattern: &[&str], node: &[&str]) -> bool {
    let Some((first, rest)) = pattern.split_first() else {
        return node.is_empty();
    };
    if *first == "*" {
        if rest.is_empty() {
            return !node.is_empty();
        }
        return (1..=node.len()).any(|skip| segments_match(rest, &node[skip..]));
    }
    match node.split_first() {
        Some((segment, rest_node)) if segment == first => segments_match(rest, rest_node),
        _ => false,
    }
}

#[must_use]
pub fn node_rank(node: &PermNode, requested: &str, world: Option<&str>) -> Option<NodeRank> {
    if !node.matches(requested, world) {
        return None;
    }
    Some(NodeRank {
        exact: !node.node.contains('*'),
        specificity: node.node.chars().filter(|ch| *ch != '*').count(),
        world_scoped: node.world.is_some(),
        negative: !node.value,
    })
}

#[must_use]
pub fn resolve_nodes(nodes: &[PermNode], requested: &str, world: Option<&str>) -> Option<bool> {
    let mut best: Option<(NodeRank, bool)> = None;
    for node in nodes {
        let Some(rank) = node_rank(node, requested, world) else {
            continue;
        };
        let wins = best.as_ref().is_none_or(|(best_rank, _)| rank > *best_rank);
        if wins {
            best = Some((rank, node.value));
        }
    }
    best.map(|(_, value)| value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wildcard_matching_rules() {
        assert!(wildcard_matches("*", "a.b.c"));
        assert!(wildcard_matches("foo.*", "foo.bar"));
        assert!(wildcard_matches("foo.*", "foo.bar.baz"));
        assert!(!wildcard_matches("foo.*", "foo"));
        assert!(!wildcard_matches("foo.*", "foobar.bar"));
        assert!(wildcard_matches("a.*.c", "a.b.c"));
        assert!(!wildcard_matches("a.*.c", "a.c"));
        assert!(wildcard_matches("a.b", "a.b"));
        assert!(!wildcard_matches("a.b", "a.b.c"));
    }

    #[test]
    fn rank_prefers_exact_then_specificity_world_and_negative() {
        let exact = PermNode::new("a.b", true, None);
        let wildcard = PermNode::new("a.*", true, None);
        let specific = PermNode::new("a.b.*", true, None);
        let broad = PermNode::new("a.*", true, None);
        let positive = PermNode::new("a.b", true, None);
        let negative = PermNode::new("a.b", false, None);

        assert!(node_rank(&exact, "a.b", None) > node_rank(&wildcard, "a.b", None));
        assert!(node_rank(&specific, "a.b.c", None) > node_rank(&broad, "a.b.c", None));
        assert!(node_rank(&negative, "a.b", None) > node_rank(&positive, "a.b", None));

        let global = PermNode::new("a.b", true, None);
        let scoped = PermNode::new("a.b", true, Some("nether".to_owned()));
        assert!(
            node_rank(&scoped, "a.b", Some("nether")) > node_rank(&global, "a.b", Some("nether"))
        );
        assert_eq!(node_rank(&scoped, "a.b", Some("overworld")), None);
        assert_eq!(node_rank(&scoped, "a.b", None), None);
    }

    #[test]
    fn resolve_nodes_negative_wins_equal_specificity() {
        let nodes = vec![
            PermNode::new("a.b", true, None),
            PermNode::new("a.b", false, None),
        ];
        assert_eq!(resolve_nodes(&nodes, "a.b", None), Some(false));
        let nodes = vec![
            PermNode::new("a.b", false, None),
            PermNode::new("a.b.c", true, None),
        ];
        assert_eq!(resolve_nodes(&nodes, "a.b.c", None), Some(true));
    }
}
