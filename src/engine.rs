//! Thread-safe permission engine backing the plugin service.

use std::collections::{BTreeSet, VecDeque};
use std::sync::{RwLock, RwLockReadGuard, RwLockWriteGuard};

use sunrise_plugin_sdk::config::ConfigStore;
use sunrise_plugin_sdk::error::SdkResult;
use sunrise_plugin_sdk::identity::{PlayerId, PlayerRef};
use sunrise_plugin_sdk::permission::{PermissionProvider, Tristate};

use crate::model::{
    DEFAULT_GROUP, Group, NodeRank, PermNode, PermsState, User, node_rank, resolve_nodes,
};
use crate::storage;

pub struct PermsService {
    state: RwLock<PermsState>,
}

impl PermsService {
    #[must_use]
    pub fn new() -> Self {
        Self {
            state: RwLock::new(PermsState::default()),
        }
    }

    #[must_use]
    pub fn with_state(mut state: PermsState) -> Self {
        state.ensure_default_group();
        Self {
            state: RwLock::new(state),
        }
    }

    fn read(&self) -> RwLockReadGuard<'_, PermsState> {
        match self.state.read() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    fn write(&self) -> RwLockWriteGuard<'_, PermsState> {
        match self.state.write() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    #[must_use]
    pub fn snapshot(&self) -> PermsState {
        self.read().clone()
    }

    pub fn replace_state(&self, mut state: PermsState) {
        state.ensure_default_group();
        *self.write() = state;
    }

    pub fn load_from(&self, config: &dyn ConfigStore) -> SdkResult<()> {
        let state = storage::load_state(config)?;
        self.replace_state(state);
        Ok(())
    }

    pub fn persist(&self, config: &dyn ConfigStore) -> SdkResult<()> {
        let snapshot = self.snapshot();
        storage::save_state(config, &snapshot)
    }

    #[must_use]
    pub fn check(&self, player: PlayerId, node: &str, world: Option<&str>) -> Tristate {
        resolve_in(&self.read(), player, node, world).into()
    }

    #[must_use]
    pub fn has_admin(&self, player: PlayerId) -> bool {
        let state = self.read();
        ["sunrise.perms.admin", "luckperms.*", "lp.*"]
            .iter()
            .any(|node| resolve_in(&state, player, node, None) == Some(true))
    }

    pub fn create_group(&self, name: &str, weight: i32) -> Result<(), String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("group name must not be empty".to_owned());
        }
        let mut state = self.write();
        if state.groups.contains_key(name) {
            return Err(format!("group '{name}' already exists"));
        }
        state
            .groups
            .insert(name.to_owned(), Group::new(name, weight));
        Ok(())
    }

    pub fn delete_group(&self, name: &str) -> Result<(), String> {
        if name == DEFAULT_GROUP {
            return Err("the default group cannot be deleted".to_owned());
        }
        let mut state = self.write();
        if state.groups.remove(name).is_none() {
            return Err(format!("group '{name}' does not exist"));
        }
        for group in state.groups.values_mut() {
            group.parents.retain(|parent| parent != name);
        }
        for user in state.users.values_mut() {
            user.parents.retain(|parent| parent != name);
            if user.primary_group.as_deref() == Some(name) {
                user.primary_group = Some(DEFAULT_GROUP.to_owned());
            }
        }
        Ok(())
    }

    pub fn set_group_permission(
        &self,
        group: &str,
        node: &str,
        value: bool,
        world: Option<String>,
    ) -> Result<(), String> {
        let node = validate_node(node)?;
        let world = normalize_world(world);
        let mut state = self.write();
        let Some(entry) = state.groups.get_mut(group) else {
            return Err(format!("group '{group}' does not exist"));
        };
        upsert_node(&mut entry.permissions, node, value, world);
        Ok(())
    }

    pub fn unset_group_permission(
        &self,
        group: &str,
        node: &str,
        world: Option<&str>,
    ) -> Result<bool, String> {
        let node = validate_node(node)?;
        let mut state = self.write();
        let Some(entry) = state.groups.get_mut(group) else {
            return Err(format!("group '{group}' does not exist"));
        };
        Ok(remove_node(&mut entry.permissions, node, world))
    }

    pub fn add_group_parent(&self, group: &str, parent: &str) -> Result<(), String> {
        let mut state = self.write();
        if !state.groups.contains_key(group) {
            return Err(format!("group '{group}' does not exist"));
        }
        if !state.groups.contains_key(parent) {
            return Err(format!("parent group '{parent}' does not exist"));
        }
        if group == parent || parent_reaches(&state, parent, group) {
            return Err(format!(
                "adding parent '{parent}' to '{group}' would create an inheritance cycle"
            ));
        }
        let Some(entry) = state.groups.get_mut(group) else {
            return Err(format!("group '{group}' does not exist"));
        };
        if !entry.parents.iter().any(|existing| existing == parent) {
            entry.parents.push(parent.to_owned());
        }
        Ok(())
    }

    pub fn remove_group_parent(&self, group: &str, parent: &str) -> Result<bool, String> {
        let mut state = self.write();
        let Some(entry) = state.groups.get_mut(group) else {
            return Err(format!("group '{group}' does not exist"));
        };
        let before = entry.parents.len();
        entry.parents.retain(|existing| existing != parent);
        Ok(entry.parents.len() < before)
    }

    pub fn set_group_prefix(&self, group: &str, prefix: Option<String>) -> Result<(), String> {
        let mut state = self.write();
        let Some(entry) = state.groups.get_mut(group) else {
            return Err(format!("group '{group}' does not exist"));
        };
        entry.prefix = prefix;
        Ok(())
    }

    pub fn set_group_suffix(&self, group: &str, suffix: Option<String>) -> Result<(), String> {
        let mut state = self.write();
        let Some(entry) = state.groups.get_mut(group) else {
            return Err(format!("group '{group}' does not exist"));
        };
        entry.suffix = suffix;
        Ok(())
    }

    pub fn ensure_user(&self, id: PlayerId, username: &str) -> bool {
        let mut state = self.write();
        let key = id.to_string();
        let existed = state.users.contains_key(&key);
        let user = state
            .users
            .entry(key.clone())
            .or_insert_with(|| User::new(key.clone(), username));
        if !username.is_empty() {
            user.username = username.to_owned();
            state.usernames.insert(username.to_ascii_lowercase(), key);
        }
        !existed
    }

    pub fn set_user_permission(
        &self,
        player: PlayerId,
        node: &str,
        value: bool,
        world: Option<String>,
    ) -> Result<(), String> {
        let node = validate_node(node)?;
        let world = normalize_world(world);
        let mut state = self.write();
        let key = player.to_string();
        let Some(user) = state.users.get_mut(&key) else {
            return Err(format!("user '{player}' does not exist"));
        };
        upsert_node(&mut user.permissions, node, value, world);
        Ok(())
    }

    pub fn unset_user_permission(
        &self,
        player: PlayerId,
        node: &str,
        world: Option<&str>,
    ) -> Result<bool, String> {
        let node = validate_node(node)?;
        let mut state = self.write();
        let key = player.to_string();
        let Some(user) = state.users.get_mut(&key) else {
            return Err(format!("user '{player}' does not exist"));
        };
        Ok(remove_node(&mut user.permissions, node, world))
    }

    pub fn add_user_parent(&self, player: PlayerId, group: &str) -> Result<(), String> {
        let mut state = self.write();
        if !state.groups.contains_key(group) {
            return Err(format!("group '{group}' does not exist"));
        }
        let key = player.to_string();
        let Some(user) = state.users.get_mut(&key) else {
            return Err(format!("user '{player}' does not exist"));
        };
        if !user.parents.iter().any(|existing| existing == group) {
            user.parents.push(group.to_owned());
        }
        Ok(())
    }

    pub fn remove_user_parent(&self, player: PlayerId, group: &str) -> Result<bool, String> {
        let mut state = self.write();
        let key = player.to_string();
        let Some(user) = state.users.get_mut(&key) else {
            return Err(format!("user '{player}' does not exist"));
        };
        let before = user.parents.len();
        user.parents.retain(|existing| existing != group);
        if user.primary_group.as_deref() == Some(group) {
            user.primary_group = Some(DEFAULT_GROUP.to_owned());
        }
        Ok(user.parents.len() < before)
    }

    pub fn set_user_primary_group(&self, player: PlayerId, group: &str) -> Result<(), String> {
        let mut state = self.write();
        if !state.groups.contains_key(group) {
            return Err(format!("group '{group}' does not exist"));
        }
        let key = player.to_string();
        let Some(user) = state.users.get_mut(&key) else {
            return Err(format!("user '{player}' does not exist"));
        };
        user.primary_group = Some(group.to_owned());
        if !user.parents.iter().any(|existing| existing == group) {
            user.parents.push(group.to_owned());
        }
        Ok(())
    }

    #[must_use]
    pub fn find_user(&self, name: &str) -> Option<PlayerRef> {
        let state = self.read();
        if let Ok(id) = PlayerId::parse_str(name) {
            let key = id.to_string();
            if let Some(user) = state.users.get(&key) {
                return Some(PlayerRef::new(id, user.username.clone()));
            }
        }
        let key = state.usernames.get(&name.to_ascii_lowercase())?;
        let id = PlayerId::parse_str(key).ok()?;
        let username = state
            .users
            .get(key)
            .map_or_else(|| name.to_owned(), |user| user.username.clone());
        Some(PlayerRef::new(id, username))
    }

    #[must_use]
    pub fn group_info(&self, name: &str) -> Option<Group> {
        self.read().groups.get(name).cloned()
    }

    #[must_use]
    pub fn user_info(&self, player: PlayerId) -> Option<User> {
        self.read().users.get(&player.to_string()).cloned()
    }

    #[must_use]
    pub fn group_list(&self) -> Vec<Group> {
        self.read().groups.values().cloned().collect()
    }
}

impl Default for PermsService {
    fn default() -> Self {
        Self::new()
    }
}

impl PermissionProvider for PermsService {
    fn check_permission(&self, player: PlayerId, node: &str) -> Tristate {
        self.check(player, node, None)
    }
}

fn validate_node(node: &str) -> Result<&str, String> {
    let node = node.trim();
    if node.is_empty() {
        return Err("permission node must not be empty".to_owned());
    }
    Ok(node)
}

fn normalize_world(world: Option<String>) -> Option<String> {
    world.and_then(|value| {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_owned())
        }
    })
}

fn upsert_node(nodes: &mut Vec<PermNode>, node: &str, value: bool, world: Option<String>) {
    if let Some(existing) = nodes
        .iter_mut()
        .find(|entry| entry.same_target(node, world.as_deref()))
    {
        existing.value = value;
        return;
    }
    nodes.push(PermNode::new(node.to_owned(), value, world));
}

fn remove_node(nodes: &mut Vec<PermNode>, node: &str, world: Option<&str>) -> bool {
    let before = nodes.len();
    nodes.retain(|entry| {
        if entry.node != node {
            return true;
        }
        match world {
            Some(target) => !entry
                .world
                .as_deref()
                .is_some_and(|entry_world| entry_world.eq_ignore_ascii_case(target)),
            None => false,
        }
    });
    nodes.len() < before
}

fn parent_reaches(state: &PermsState, start: &str, target: &str) -> bool {
    let mut visited = BTreeSet::new();
    let mut queue = VecDeque::new();
    queue.push_back(start.to_owned());
    while let Some(current) = queue.pop_front() {
        if current == target {
            return true;
        }
        if !visited.insert(current.clone()) {
            continue;
        }
        if let Some(group) = state.groups.get(&current) {
            for parent in &group.parents {
                if !visited.contains(parent) {
                    queue.push_back(parent.clone());
                }
            }
        }
    }
    false
}

fn reachable_group_names(state: &PermsState, user: Option<&User>) -> Vec<String> {
    let mut seeds = Vec::new();
    if let Some(user) = user {
        if let Some(primary) = &user.primary_group {
            seeds.push(primary.clone());
        }
        seeds.extend(user.parents.iter().cloned());
    }
    seeds.push(DEFAULT_GROUP.to_owned());

    let mut visited = BTreeSet::new();
    let mut queue: VecDeque<String> = seeds.into();
    while let Some(current) = queue.pop_front() {
        if !visited.insert(current.clone()) {
            continue;
        }
        if let Some(group) = state.groups.get(&current) {
            for parent in &group.parents {
                if !visited.contains(parent) {
                    queue.push_back(parent.clone());
                }
            }
        }
    }

    let mut names: Vec<String> = visited
        .into_iter()
        .filter(|name| state.groups.contains_key(name))
        .collect();
    names.sort_by(|left, right| {
        let left_weight = state.groups.get(left).map_or(0, |group| group.weight);
        let right_weight = state.groups.get(right).map_or(0, |group| group.weight);
        right_weight.cmp(&left_weight).then_with(|| left.cmp(right))
    });
    names
}

fn resolve_in(
    state: &PermsState,
    player: PlayerId,
    requested: &str,
    world: Option<&str>,
) -> Option<bool> {
    if requested.trim().is_empty() {
        return None;
    }
    let user = state.users.get(&player.to_string());
    if let Some(user) = user
        && let Some(value) = resolve_nodes(&user.permissions, requested, world)
    {
        return Some(value);
    }
    let names = reachable_group_names(state, user);
    let mut best: Option<(i32, NodeRank, bool, String)> = None;
    for name in names {
        let Some(group) = state.groups.get(&name) else {
            continue;
        };
        for permission in &group.permissions {
            let Some(rank) = node_rank(permission, requested, world) else {
                continue;
            };
            let wins = match &best {
                None => true,
                Some((best_weight, best_rank, _, best_name)) => {
                    group.weight > *best_weight
                        || (group.weight == *best_weight
                            && (rank > *best_rank
                                || (rank == *best_rank && group.name < *best_name)))
                }
            };
            if wins {
                best = Some((group.weight, rank, permission.value, group.name.clone()));
            }
        }
    }
    best.map(|(_, _, value, _)| value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_group_exists_and_resolves_undefined() {
        let service = PermsService::new();
        let player = PlayerId::new(1);
        assert_eq!(service.check(player, "any.node", None), Tristate::Undefined);
        assert_eq!(
            service.check_permission(player, "any.node"),
            Tristate::Undefined
        );
        assert!(!service.has_admin(player));
        let groups = service.group_list();
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].name, DEFAULT_GROUP);
    }
}
