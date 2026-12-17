//! `/lp` command parsing and execution over a [`PermsService`].

use sunrise_plugin_sdk::config::ConfigStore;
use sunrise_plugin_sdk::identity::{PlayerId, PlayerRef};

use crate::engine::PermsService;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandOutput {
    pub messages: Vec<String>,
    pub ok: bool,
    pub changed: bool,
}

impl CommandOutput {
    fn result(messages: Vec<String>, changed: bool) -> Self {
        Self {
            messages,
            ok: true,
            changed,
        }
    }

    fn err(message: impl Into<String>) -> Self {
        Self {
            messages: vec![message.into()],
            ok: false,
            changed: false,
        }
    }
}

type Outcome = Result<(Vec<String>, bool), String>;

pub fn dispatch(
    service: &PermsService,
    args: &[String],
    config: &dyn ConfigStore,
    resolve_player: &mut dyn FnMut(&str) -> Option<PlayerRef>,
) -> CommandOutput {
    if args.is_empty() {
        return CommandOutput::err(
            "Usage: /lp <creategroup|deletegroup|listgroups|group|user|check|reload>",
        );
    }
    let outcome = match args[0].to_ascii_lowercase().as_str() {
        "creategroup" => cmd_creategroup(service, &args[1..]),
        "deletegroup" => cmd_deletegroup(service, &args[1..]),
        "listgroups" => cmd_listgroups(service),
        "group" => cmd_group(service, &args[1..]),
        "user" => cmd_user(service, &args[1..], resolve_player),
        "check" => cmd_check(service, &args[1..], resolve_player),
        "reload" => match service.load_from(config) {
            Ok(()) => Ok((vec!["Reloaded permission state.".to_owned()], false)),
            Err(err) => Err(format!("Failed to reload permission state: {err}")),
        },
        other => Err(format!("Unknown /lp subcommand '{other}'.")),
    };
    finish(service, config, outcome)
}

fn finish(service: &PermsService, config: &dyn ConfigStore, outcome: Outcome) -> CommandOutput {
    match outcome {
        Ok((messages, changed)) => {
            if changed && let Err(err) = service.persist(config) {
                return CommandOutput::err(format!("Failed to save permission state: {err}"));
            }
            CommandOutput::result(messages, changed)
        }
        Err(message) => CommandOutput::err(message),
    }
}

fn cmd_creategroup(service: &PermsService, args: &[String]) -> Outcome {
    let Some(name) = args.first() else {
        return Err("Usage: /lp creategroup <name> [weight]".to_owned());
    };
    let weight = match args.get(1) {
        Some(raw) => raw
            .parse::<i32>()
            .map_err(|_| format!("Invalid weight '{raw}'."))?,
        None => 0,
    };
    if args.len() > 2 {
        return Err("Usage: /lp creategroup <name> [weight]".to_owned());
    }
    service.create_group(name, weight)?;
    Ok((
        vec![format!("Created group {name} (weight {weight}).")],
        true,
    ))
}

fn cmd_deletegroup(service: &PermsService, args: &[String]) -> Outcome {
    let Some(name) = args.first() else {
        return Err("Usage: /lp deletegroup <name>".to_owned());
    };
    service.delete_group(name)?;
    Ok((vec![format!("Deleted group {name}.")], true))
}

fn cmd_listgroups(service: &PermsService) -> Outcome {
    let groups = service.group_list();
    let listing = groups
        .iter()
        .map(|group| format!("{}({})", group.name, group.weight))
        .collect::<Vec<_>>()
        .join(", ");
    Ok((vec![format!("Groups ({}): {listing}", groups.len())], false))
}

fn cmd_group(service: &PermsService, args: &[String]) -> Outcome {
    let Some(group) = args.first() else {
        return Err("Usage: /lp group <group> <permission|parent|meta|info> ...".to_owned());
    };
    let Some(action) = args.get(1) else {
        return Err("Usage: /lp group <group> <permission|parent|meta|info> ...".to_owned());
    };
    match action.to_ascii_lowercase().as_str() {
        "permission" => cmd_group_permission(service, group, &args[2..]),
        "parent" => cmd_group_parent(service, group, &args[2..]),
        "meta" => cmd_group_meta(service, group, &args[2..]),
        "info" => cmd_group_info(service, group),
        other => Err(format!("Unknown group action '{other}'.")),
    }
}

fn cmd_group_permission(service: &PermsService, group: &str, args: &[String]) -> Outcome {
    let Some(action) = args.first() else {
        return Err(
            "Usage: /lp group <group> permission <set|unset> <node> [true|false] [world]"
                .to_owned(),
        );
    };
    let Some(node) = args.get(1) else {
        return Err(
            "Usage: /lp group <group> permission <set|unset> <node> [true|false] [world]"
                .to_owned(),
        );
    };
    match action.to_ascii_lowercase().as_str() {
        "set" => {
            let (value, world) = parse_set_options(&args[2..])?;
            let scope = world
                .as_deref()
                .map_or_else(String::new, |world| format!("@{world}"));
            service.set_group_permission(group, node, value, world)?;
            Ok((
                vec![format!("Set {node} to {value} for group {group}{scope}.")],
                true,
            ))
        }
        "unset" => {
            let world = args.get(2).map(String::as_str);
            if args.len() > 3 {
                return Err("Usage: /lp group <group> permission unset <node> [world]".to_owned());
            }
            let removed = service.unset_group_permission(group, node, world)?;
            Ok((vec![format!("Unset {node} from group {group}.")], removed))
        }
        other => Err(format!("Unknown permission action '{other}'.")),
    }
}

fn cmd_group_parent(service: &PermsService, group: &str, args: &[String]) -> Outcome {
    let Some(action) = args.first() else {
        return Err("Usage: /lp group <group> parent <add|remove> <parent>".to_owned());
    };
    let Some(parent) = args.get(1) else {
        return Err("Usage: /lp group <group> parent <add|remove> <parent>".to_owned());
    };
    match action.to_ascii_lowercase().as_str() {
        "add" => {
            service.add_group_parent(group, parent)?;
            Ok((
                vec![format!("Added parent {parent} to group {group}.")],
                true,
            ))
        }
        "remove" => {
            let removed = service.remove_group_parent(group, parent)?;
            Ok((
                vec![format!("Removed parent {parent} from group {group}.")],
                removed,
            ))
        }
        other => Err(format!("Unknown parent action '{other}'.")),
    }
}

fn cmd_group_meta(service: &PermsService, group: &str, args: &[String]) -> Outcome {
    let Some(action) = args.first() else {
        return Err("Usage: /lp group <group> meta <setprefix|setsuffix> <text>".to_owned());
    };
    let text = args[1..].join(" ");
    match action.to_ascii_lowercase().as_str() {
        "setprefix" => {
            let value = if text.is_empty() {
                None
            } else {
                Some(text.clone())
            };
            service.set_group_prefix(group, value)?;
            Ok((
                vec![format!("Set prefix of group {group} to '{text}'.")],
                true,
            ))
        }
        "setsuffix" => {
            let value = if text.is_empty() {
                None
            } else {
                Some(text.clone())
            };
            service.set_group_suffix(group, value)?;
            Ok((
                vec![format!("Set suffix of group {group} to '{text}'.")],
                true,
            ))
        }
        other => Err(format!("Unknown meta action '{other}'.")),
    }
}

fn cmd_group_info(service: &PermsService, group: &str) -> Outcome {
    let Some(info) = service.group_info(group) else {
        return Err(format!("group '{group}' does not exist"));
    };
    let mut messages = vec![format!(
        "Group {}: weight={}, parents=[{}], prefix={}, suffix={}, meta={}",
        info.name,
        info.weight,
        info.parents.join(", "),
        info.prefix.as_deref().unwrap_or("-"),
        info.suffix.as_deref().unwrap_or("-"),
        info.meta.len()
    )];
    messages.push(format_nodes("Permissions", &info.permissions));
    Ok((messages, false))
}

fn cmd_user(
    service: &PermsService,
    args: &[String],
    resolve_player: &mut dyn FnMut(&str) -> Option<PlayerRef>,
) -> Outcome {
    let Some(name) = args.first() else {
        return Err("Usage: /lp user <player> <parent|permission|info> ...".to_owned());
    };
    let Some(action) = args.get(1) else {
        return Err("Usage: /lp user <player> <parent|permission|info> ...".to_owned());
    };
    let Some((player_id, username)) = resolve_target(service, name, resolve_player) else {
        return Err(format!("Unknown player '{name}'."));
    };
    let created = service.ensure_user(player_id, &username);
    match action.to_ascii_lowercase().as_str() {
        "parent" => cmd_user_parent(service, player_id, &username, created, &args[2..]),
        "permission" => cmd_user_permission(service, player_id, &username, created, &args[2..]),
        "info" => {
            let Some(info) = service.user_info(player_id) else {
                return Err(format!("user '{name}' does not exist"));
            };
            let mut messages = vec![format!(
                "User {} ({}): primary_group={}, parents=[{}], meta={}",
                info.username,
                info.id,
                info.primary_group.as_deref().unwrap_or("-"),
                info.parents.join(", "),
                info.meta.len()
            )];
            messages.push(format_nodes("Permissions", &info.permissions));
            Ok((messages, created))
        }
        other => Err(format!("Unknown user action '{other}'.")),
    }
}

fn cmd_user_parent(
    service: &PermsService,
    player: PlayerId,
    username: &str,
    created: bool,
    args: &[String],
) -> Outcome {
    let Some(action) = args.first() else {
        return Err("Usage: /lp user <player> parent <add|remove|set> <group>".to_owned());
    };
    let Some(group) = args.get(1) else {
        return Err("Usage: /lp user <player> parent <add|remove|set> <group>".to_owned());
    };
    match action.to_ascii_lowercase().as_str() {
        "add" => {
            service.add_user_parent(player, group)?;
            Ok((vec![format!("Added {username} to group {group}.")], true))
        }
        "remove" => {
            let removed = service.remove_user_parent(player, group)?;
            Ok((
                vec![format!("Removed {username} from group {group}.")],
                removed || created,
            ))
        }
        "set" => {
            service.set_user_primary_group(player, group)?;
            Ok((
                vec![format!("Set primary group of {username} to {group}.")],
                true,
            ))
        }
        other => Err(format!("Unknown parent action '{other}'.")),
    }
}

fn cmd_user_permission(
    service: &PermsService,
    player: PlayerId,
    username: &str,
    created: bool,
    args: &[String],
) -> Outcome {
    let Some(action) = args.first() else {
        return Err(
            "Usage: /lp user <player> permission <set|unset> <node> [true|false] [world]"
                .to_owned(),
        );
    };
    let Some(node) = args.get(1) else {
        return Err(
            "Usage: /lp user <player> permission <set|unset> <node> [true|false] [world]"
                .to_owned(),
        );
    };
    match action.to_ascii_lowercase().as_str() {
        "set" => {
            let (value, world) = parse_set_options(&args[2..])?;
            service.set_user_permission(player, node, value, world)?;
            Ok((
                vec![format!("Set {node} to {value} for user {username}.")],
                true,
            ))
        }
        "unset" => {
            let world = args.get(2).map(String::as_str);
            if args.len() > 3 {
                return Err("Usage: /lp user <player> permission unset <node> [world]".to_owned());
            }
            let removed = service.unset_user_permission(player, node, world)?;
            Ok((
                vec![format!("Unset {node} from user {username}.")],
                removed || created,
            ))
        }
        other => Err(format!("Unknown permission action '{other}'.")),
    }
}

fn cmd_check(
    service: &PermsService,
    args: &[String],
    resolve_player: &mut dyn FnMut(&str) -> Option<PlayerRef>,
) -> Outcome {
    let Some(name) = args.first() else {
        return Err("Usage: /lp check <player> <node> [world]".to_owned());
    };
    let Some(node) = args.get(1) else {
        return Err("Usage: /lp check <player> <node> [world]".to_owned());
    };
    let world = args.get(2).map(String::as_str);
    if args.len() > 3 {
        return Err("Usage: /lp check <player> <node> [world]".to_owned());
    }
    let Some((player_id, username)) = resolve_target(service, name, resolve_player) else {
        return Err(format!("Unknown player '{name}'."));
    };
    let state = service.check(player_id, node, world);
    let label = match state {
        sunrise_plugin_sdk::permission::Tristate::True => "true",
        sunrise_plugin_sdk::permission::Tristate::False => "false",
        sunrise_plugin_sdk::permission::Tristate::Undefined => "undefined",
        _ => "undefined",
    };
    let scope = match world {
        Some(world) => format!("@{world}"),
        None => String::new(),
    };
    Ok((
        vec![format!(
            "Permission check {username} {node}{scope} => {label}"
        )],
        false,
    ))
}

fn resolve_target(
    service: &PermsService,
    name: &str,
    resolve_player: &mut dyn FnMut(&str) -> Option<PlayerRef>,
) -> Option<(PlayerId, String)> {
    if let Some(found) = service.find_user(name) {
        return Some((found.id, found.name));
    }
    if let Ok(id) = PlayerId::parse_str(name) {
        return Some((id, name.to_owned()));
    }
    resolve_player(name).map(|found| (found.id, found.name))
}

fn parse_set_options(rest: &[String]) -> Result<(bool, Option<String>), String> {
    if rest.len() > 2 {
        return Err("Usage: permission set <node> [true|false] [world]".to_owned());
    }
    let (value, world_index) = match rest.first() {
        None => (true, 1),
        Some(raw) if raw.eq_ignore_ascii_case("true") => (true, 1),
        Some(raw) if raw.eq_ignore_ascii_case("false") => (false, 1),
        Some(_) => (true, 0),
    };
    let world = match world_index {
        0 => rest.first().cloned(),
        _ => rest.get(1).cloned(),
    };
    let world = world.and_then(|value| {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_owned())
        }
    });
    Ok((value, world))
}

fn format_nodes(label: &str, nodes: &[crate::model::PermNode]) -> String {
    if nodes.is_empty() {
        return format!("{label}: none");
    }
    let rendered = nodes
        .iter()
        .map(|node| match &node.world {
            Some(world) => format!("{}={}@{}", node.node, node.value, world),
            None => format!("{}={}", node.node, node.value),
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!("{label}: {rendered}")
}
