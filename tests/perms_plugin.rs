//! End-to-end lifecycle, permission gating, and persistence tests for the SDK plugin.

use sunrise_perms::engine::PermsService;
use sunrise_perms::{ADMIN_PERMISSION, PLUGIN_NAME, SunrisePermsPlugin};
use sunrise_plugin_sdk::actor::{CommandActor, VecMessageSink};
use sunrise_plugin_sdk::config::ConfigStore;
use sunrise_plugin_sdk::event::dispatch_event_observe;
use sunrise_plugin_sdk::events::player::{PlayerJoinEvent, PlayerQuitEvent};
use sunrise_plugin_sdk::identity::{PlayerId, PlayerRef, WorldId};
use sunrise_plugin_sdk::live_host::LiveServerHost;
use sunrise_plugin_sdk::manager::{PluginManager, PluginState};
use sunrise_plugin_sdk::permission::{MapPermissionProvider, Tristate};
use sunrise_plugin_sdk::player::MockPlayer;
use sunrise_plugin_sdk::plugin::CommandResult;
use sunrise_plugin_sdk::spatial::Location;

fn dispatch(
    host: &mut LiveServerHost,
    actor: &CommandActor,
    line: &str,
) -> (Option<CommandResult>, Vec<String>) {
    let dispatcher = std::mem::take(host.commands_mut());
    let mut sink = VecMessageSink::new();
    let result = dispatcher.dispatch(actor, host, line, &mut sink).ok();
    *host.commands_mut() = dispatcher;
    (result, sink.messages().to_vec())
}

#[test]
fn plugin_lifecycle_commands_gating_and_persistence() {
    let mut host = LiveServerHost::new();
    host.server_mut()
        .set_permission_provider(Box::new(MapPermissionProvider::new()));
    let mut manager = PluginManager::new();
    let plugin = SunrisePermsPlugin::new();
    let service = plugin.service();
    assert!(manager.register(Box::new(plugin)).is_ok());
    assert!(manager.enable_plugin(PLUGIN_NAME, &mut host).is_ok());
    assert_eq!(manager.state(PLUGIN_NAME), Some(&PluginState::Enabled));
    assert_eq!(
        host.services()
            .require::<PermsService>()
            .map(|s| std::sync::Arc::ptr_eq(&s, &service)),
        Ok(true)
    );

    let world = match WorldId::new("overworld") {
        Ok(world) => world,
        Err(err) => panic!("{err}"),
    };
    let steve = PlayerId::new(0x1111_1111_1111_1111_1111_1111_1111_1111);
    let location = Location::at(world, 0.0, 64.0, 0.0);
    host.server_mut()
        .add_player(MockPlayer::new(steve, "Steve", location.clone()));
    let mut join = PlayerJoinEvent {
        player: steve,
        join_message: None,
    };
    assert!(dispatch_event_observe(&mut host, &mut join).is_ok());
    assert!(service.find_user("Steve").is_some());

    let actor = CommandActor::player(PlayerRef::new(steve, "Steve"), Some(location.clone()));
    let (result, messages) = dispatch(&mut host, &actor, "/lp listgroups");
    assert!(!matches!(result, Some(CommandResult::Ok(_))), "{result:?}");
    assert!(messages.join("\n").contains("do not have permission"));

    service
        .set_user_permission(steve, ADMIN_PERMISSION, true, None)
        .unwrap_or_else(|err| panic!("{err}"));
    let mut perms = MapPermissionProvider::new();
    perms.set(steve, ADMIN_PERMISSION, Tristate::True);
    host.server_mut().set_permission_provider(Box::new(perms));
    let (result, messages) = dispatch(&mut host, &actor, "/lp creategroup admin 100");
    assert!(matches!(result, Some(CommandResult::Ok(_))), "{result:?}");
    assert!(
        messages.join("\n").contains("Created group admin"),
        "{messages:?}"
    );

    let (result, _) = dispatch(
        &mut host,
        &actor,
        "/lp group admin permission set check.node true nether",
    );
    assert!(matches!(result, Some(CommandResult::Ok(_))));
    let (result, _) = dispatch(&mut host, &actor, "/lp user Steve parent add admin");
    assert!(matches!(result, Some(CommandResult::Ok(_))));
    let (result, messages) = dispatch(
        &mut host,
        &actor,
        "/luckperms check Steve check.node nether",
    );
    assert!(matches!(result, Some(CommandResult::Ok(_))));
    assert!(messages.join("\n").contains("=> true"), "{messages:?}");

    let (result, messages) = dispatch(&mut host, &actor, "/perms check Steve check.node");
    assert!(matches!(result, Some(CommandResult::Ok(_))));
    assert!(messages.join("\n").contains("=> undefined"), "{messages:?}");

    let mut quit = PlayerQuitEvent {
        player: steve,
        quit_message: None,
    };
    assert!(dispatch_event_observe(&mut host, &mut quit).is_ok());
    let raw = host.server().config().load_raw("sunrise-perms/state.json");
    assert!(matches!(raw, Ok(Some(_))), "{raw:?}");

    assert!(manager.disable_plugin(PLUGIN_NAME, &mut host).is_ok());
    assert_eq!(manager.state(PLUGIN_NAME), Some(&PluginState::Disabled));
    let raw = host.server().config().load_raw("sunrise-perms/state.json");
    let Some(raw) = raw.ok().flatten() else {
        panic!("state was not persisted on disable");
    };
    assert!(raw.contains("\"admin\""), "{raw}");

    let mut host2 = LiveServerHost::new();
    host2
        .server_mut()
        .config_mut()
        .save_raw("sunrise-perms/state.json", &raw)
        .unwrap_or_else(|err| panic!("{err}"));
    let mut manager2 = PluginManager::new();
    assert!(
        manager2
            .register(Box::new(SunrisePermsPlugin::new()))
            .is_ok()
    );
    assert!(manager2.enable_plugin(PLUGIN_NAME, &mut host2).is_ok());
    let Some(reloaded) = host2.services().get::<PermsService>() else {
        panic!("service missing");
    };
    assert_eq!(
        reloaded.check(steve, "check.node", Some("nether")),
        sunrise_plugin_sdk::permission::Tristate::True
    );
    assert!(manager2.disable_plugin(PLUGIN_NAME, &mut host2).is_ok());
}
