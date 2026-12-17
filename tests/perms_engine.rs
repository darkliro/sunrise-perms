//! Integration tests for the clean-room permission engine and command layer.

use sunrise_perms::ADMIN_PERMISSION;
use sunrise_perms::commands::{self, CommandOutput};
use sunrise_perms::engine::PermsService;
use sunrise_perms::model::{DEFAULT_GROUP, Group, PermNode, PermsState};
use sunrise_plugin_sdk::config::MemoryConfigStore;
use sunrise_plugin_sdk::identity::{PlayerId, PlayerRef};
use sunrise_plugin_sdk::permission::{PermissionProvider, Tristate};

fn args(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_owned()).collect()
}

fn run(service: &PermsService, config: &MemoryConfigStore, values: &[&str]) -> CommandOutput {
    let mut resolver = |_name: &str| -> Option<PlayerRef> { None };
    commands::dispatch(service, &args(values), config, &mut resolver)
}

#[test]
fn group_crud_and_default_protection() {
    let service = PermsService::new();
    let player = PlayerId::new(1);

    assert!(matches!(
        service.check(player, "x", None),
        Tristate::Undefined
    ));
    assert!(service.create_group("admin", 100).is_ok());
    assert!(service.create_group("admin", 50).is_err());
    assert!(service.delete_group(DEFAULT_GROUP).is_err());
    assert!(service.delete_group("admin").is_ok());
    assert!(service.delete_group("admin").is_err());
    assert_eq!(service.group_list().len(), 1);
}

#[test]
fn user_direct_nodes_beat_groups_and_support_wildcards() {
    let service = PermsService::new();
    let player = PlayerId::new(2);
    service
        .create_group("vip", 10)
        .unwrap_or_else(|e| panic!("{e}"));
    service
        .set_group_permission("vip", "server.*", true, None)
        .unwrap_or_else(|e| panic!("{e}"));
    service.ensure_user(player, "Steve");
    service
        .set_user_permission(player, "server.fly", false, None)
        .unwrap_or_else(|e| panic!("{e}"));
    service
        .add_user_parent(player, "vip")
        .unwrap_or_else(|e| panic!("{e}"));

    assert_eq!(service.check(player, "server.fly", None), Tristate::False);
    assert_eq!(service.check(player, "server.warp", None), Tristate::True);
    assert_eq!(
        service.check(player, "other.node", None),
        Tristate::Undefined
    );

    service
        .set_user_permission(player, "server.*", true, None)
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(service.check(player, "server.fly", None), Tristate::False);
    assert_eq!(service.check(player, "server.warp", None), Tristate::True);
    service
        .unset_user_permission(player, "server.fly", None)
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(service.check(player, "server.fly", None), Tristate::True);

    service
        .set_user_permission(player, "server.warp", false, None)
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(service.check(player, "server.warp", None), Tristate::False);
    assert_eq!(service.check(player, "server.fly", None), Tristate::True);
}

#[test]
fn inheritance_weights_and_cycle_detection() {
    let service = PermsService::new();
    let player = PlayerId::new(3);
    service.ensure_user(player, "Alex");
    for (name, weight) in [("low", 1), ("high", 50), ("mid", 25)] {
        service
            .create_group(name, weight)
            .unwrap_or_else(|e| panic!("{e}"));
    }
    service
        .set_group_permission("low", "shared.node", true, None)
        .unwrap_or_else(|e| panic!("{e}"));
    service
        .set_group_permission("high", "shared.node", false, None)
        .unwrap_or_else(|e| panic!("{e}"));
    service
        .add_user_parent(player, "low")
        .unwrap_or_else(|e| panic!("{e}"));
    service
        .add_user_parent(player, "high")
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(service.check(player, "shared.node", None), Tristate::False);

    service
        .add_group_parent("low", "high")
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(service.add_group_parent("high", "low").is_err());
    assert!(service.add_group_parent("high", "high").is_err());
    assert_eq!(service.check(player, "shared.node", None), Tristate::False);

    service
        .create_group("top", 100)
        .unwrap_or_else(|e| panic!("{e}"));
    service
        .set_group_permission("top", "shared.node", true, None)
        .unwrap_or_else(|e| panic!("{e}"));
    service
        .add_group_parent("high", "top")
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(service.check(player, "shared.node", None), Tristate::True);
}

#[test]
fn circular_persisted_graph_resolves_without_looping() {
    let mut state = PermsState::default();
    let mut a = Group::new("a", 1);
    a.parents.push("b".to_owned());
    a.permissions.push(PermNode::new("cycle.node", true, None));
    let mut b = Group::new("b", 2);
    b.parents.push("a".to_owned());
    b.permissions
        .push(PermNode::new("cycle.other", false, None));
    state.groups.insert("a".to_owned(), a);
    state.groups.insert("b".to_owned(), b);

    let service = PermsService::with_state(state);
    let player = PlayerId::new(4);
    service.ensure_user(player, "Cyclic");
    service
        .add_user_parent(player, "a")
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(service.check(player, "cycle.node", None), Tristate::True);
    assert_eq!(service.check(player, "cycle.other", None), Tristate::False);
}

#[test]
fn negative_nodes_override_positive_at_equal_specificity() {
    let service = PermsService::new();
    let player = PlayerId::new(5);
    service.ensure_user(player, "Neg");
    service
        .set_user_permission(player, "a.b.*", true, None)
        .unwrap_or_else(|e| panic!("{e}"));
    service
        .set_user_permission(player, "a.b.c", false, None)
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(service.check(player, "a.b.c", None), Tristate::False);
    assert_eq!(service.check(player, "a.b.d", None), Tristate::True);

    service
        .set_user_permission(player, "a.b.c", true, None)
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(service.check(player, "a.b.c", None), Tristate::True);
}

#[test]
fn world_scoped_nodes_beat_global_at_equal_specificity() {
    let service = PermsService::new();
    let player = PlayerId::new(6);
    service.ensure_user(player, "World");
    service
        .set_user_permission(player, "world.enter", true, None)
        .unwrap_or_else(|e| panic!("{e}"));
    service
        .set_user_permission(player, "world.enter", false, Some("nether".to_owned()))
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        service.check(player, "world.enter", Some("nether")),
        Tristate::False
    );
    assert_eq!(
        service.check(player, "world.enter", Some("overworld")),
        Tristate::True
    );
    assert_eq!(service.check(player, "world.enter", None), Tristate::True);

    service
        .set_user_permission(player, "world.enter", true, Some("nether".to_owned()))
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        service.check(player, "world.enter", Some("nether")),
        Tristate::True
    );
}

#[test]
fn prefix_suffix_and_meta_are_stored() {
    let service = PermsService::new();
    service
        .create_group("admin", 10)
        .unwrap_or_else(|e| panic!("{e}"));
    service
        .set_group_prefix("admin", Some("[Admin] ".to_owned()))
        .unwrap_or_else(|e| panic!("{e}"));
    service
        .set_group_suffix("admin", Some(" [AFK]".to_owned()))
        .unwrap_or_else(|e| panic!("{e}"));
    let info = service.group_info("admin");
    let Some(info) = info else {
        panic!("group missing");
    };
    assert_eq!(info.prefix.as_deref(), Some("[Admin] "));
    assert_eq!(info.suffix.as_deref(), Some(" [AFK]"));
    assert_eq!(info.weight, 10);
}

#[test]
fn permission_provider_fail_closed_and_config_roundtrip() {
    let config = MemoryConfigStore::new();
    let service = PermsService::new();
    let player = PlayerId::new(7);
    service.ensure_user(player, "Provider");
    assert!(!service.has_admin(player));
    service
        .set_user_permission(player, ADMIN_PERMISSION, true, None)
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(service.has_admin(player));
    assert_eq!(
        service.check_permission(player, "missing.node"),
        Tristate::Undefined
    );
    assert!(!service.has_permission(player, "missing.node"));
    service
        .set_user_permission(player, "allowed.node", true, None)
        .unwrap_or_else(|e| panic!("{e}"));
    service
        .set_user_permission(player, "denied.node", false, None)
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        service.check_permission(player, "allowed.node"),
        Tristate::True
    );
    assert_eq!(
        service.check_permission(player, "denied.node"),
        Tristate::False
    );
    service.persist(&config).unwrap_or_else(|e| panic!("{e}"));

    let reloaded = PermsService::new();
    reloaded
        .load_from(&config)
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        reloaded.check_permission(player, "allowed.node"),
        Tristate::True
    );
    assert_eq!(
        reloaded.check_permission(player, "denied.node"),
        Tristate::False
    );
    let found = reloaded.find_user("provider");
    assert!(found.is_some());
}

#[test]
fn commands_cover_full_lp_surface() {
    let config = MemoryConfigStore::new();
    let service = PermsService::new();
    let player = PlayerId::new(8);
    service.ensure_user(player, "Commander");
    let mut resolver = |name: &str| -> Option<PlayerRef> {
        if name.eq_ignore_ascii_case("Commander") {
            Some(PlayerRef::new(player, "Commander"))
        } else {
            None
        }
    };

    let output = commands::dispatch(
        &service,
        &args(&["creategroup", "admin", "100"]),
        &config,
        &mut resolver,
    );
    assert!(output.ok, "{output:?}");
    assert!(output.changed);

    let output = commands::dispatch(
        &service,
        &args(&[
            "group",
            "admin",
            "permission",
            "set",
            "cmd.node",
            "true",
            "nether",
        ]),
        &config,
        &mut resolver,
    );
    assert!(output.ok, "{output:?}");
    assert!(output.changed);

    let output = commands::dispatch(
        &service,
        &args(&["user", "Commander", "parent", "add", "admin"]),
        &config,
        &mut resolver,
    );
    assert!(output.ok, "{output:?}");

    let output = commands::dispatch(
        &service,
        &args(&["group", "admin", "meta", "setprefix", "[Admin]"]),
        &config,
        &mut resolver,
    );
    assert!(output.ok, "{output:?}");
    let output = commands::dispatch(
        &service,
        &args(&["group", "admin", "meta", "setsuffix", "[AFK]"]),
        &config,
        &mut resolver,
    );
    assert!(output.ok, "{output:?}");

    let output = commands::dispatch(
        &service,
        &args(&["check", "Commander", "cmd.node", "nether"]),
        &config,
        &mut resolver,
    );
    assert!(output.ok, "{output:?}");
    assert!(output.messages.join("\n").contains("=> true"));

    let output = commands::dispatch(
        &service,
        &args(&[
            "user",
            "Commander",
            "permission",
            "set",
            "user.node",
            "false",
        ]),
        &config,
        &mut resolver,
    );
    assert!(output.ok, "{output:?}");
    let output = commands::dispatch(
        &service,
        &args(&["check", "Commander", "user.node"]),
        &config,
        &mut resolver,
    );
    assert!(output.ok, "{output:?}");
    assert!(output.messages.join("\n").contains("=> false"));

    let output = commands::dispatch(
        &service,
        &args(&["user", "Commander", "permission", "unset", "user.node"]),
        &config,
        &mut resolver,
    );
    assert!(output.ok, "{output:?}");
    let output = commands::dispatch(
        &service,
        &args(&["check", "Commander", "user.node"]),
        &config,
        &mut resolver,
    );
    assert!(
        output.messages.join("\n").contains("=> undefined"),
        "{output:?}"
    );

    let output = commands::dispatch(
        &service,
        &args(&["group", "admin", "info"]),
        &config,
        &mut resolver,
    );
    assert!(output.ok, "{output:?}");
    assert!(output.messages.join("\n").contains("weight=100"));
    assert!(output.messages.join("\n").contains("[Admin]"));

    let output = commands::dispatch(
        &service,
        &args(&["user", "Commander", "info"]),
        &config,
        &mut resolver,
    );
    assert!(output.ok, "{output:?}");
    assert!(output.messages.join("\n").contains("admin"));

    let output = commands::dispatch(&service, &args(&["listgroups"]), &config, &mut resolver);
    assert!(output.ok, "{output:?}");
    assert!(output.messages.join("\n").contains("admin(100)"));

    let output = commands::dispatch(
        &service,
        &args(&["user", "Commander", "parent", "remove", "admin"]),
        &config,
        &mut resolver,
    );
    assert!(output.ok, "{output:?}");

    let output = commands::dispatch(&service, &args(&["reload"]), &config, &mut resolver);
    assert!(output.ok, "{output:?}");
    let output = commands::dispatch(
        &service,
        &args(&["check", "Commander", "cmd.node", "nether"]),
        &config,
        &mut resolver,
    );
    assert!(
        output.messages.join("\n").contains("=> undefined"),
        "{output:?}"
    );
}

#[test]
fn commands_validate_cycles_and_unknown_targets() {
    let config = MemoryConfigStore::new();
    let service = PermsService::new();
    let mut resolver = |_name: &str| -> Option<PlayerRef> { None };
    assert!(run(&service, &config, &["creategroup", "a"]).ok);
    assert!(run(&service, &config, &["creategroup", "b"]).ok);
    assert!(run(&service, &config, &["group", "a", "parent", "add", "b"]).ok);
    let output = run(&service, &config, &["group", "b", "parent", "add", "a"]);
    assert!(!output.ok);
    assert!(output.messages.join("\n").contains("cycle"));
    let output = commands::dispatch(
        &service,
        &args(&["user", "Ghost", "info"]),
        &config,
        &mut resolver,
    );
    assert!(!output.ok);
    let output = commands::dispatch(
        &service,
        &args(&["group", "missing", "info"]),
        &config,
        &mut resolver,
    );
    assert!(!output.ok);
    let output = run(&service, &config, &["unknown"]);
    assert!(!output.ok);
}
