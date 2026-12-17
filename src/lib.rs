#![forbid(unsafe_code)]
//! sunrise-perms - clean-room LuckPerms-compatible permissions plugin for Sunrise SDK 8.1.2.

pub mod commands;
pub mod engine;
pub mod model;
pub mod storage;

use std::sync::Arc;

use sunrise_plugin_sdk::actor::CommandActor;
use sunrise_plugin_sdk::brigadier::ArgumentType;
use sunrise_plugin_sdk::command::{ArgSpec, CommandSpec};
use sunrise_plugin_sdk::config::ScopedConfigStore;
use sunrise_plugin_sdk::event::EventPriority;
use sunrise_plugin_sdk::events::player::{PlayerJoinEvent, PlayerQuitEvent};
use sunrise_plugin_sdk::identity::PlayerRef;
use sunrise_plugin_sdk::manager::{Plugin, PluginContext};
use sunrise_plugin_sdk::plugin::{ApiVersion, CommandResult, PluginMeta};
use sunrise_plugin_sdk::prelude::*;

pub use engine::PermsService;
pub use model::{DEFAULT_GROUP, Group, PermNode, PermsState, User};

pub const PLUGIN_NAME: &str = "sunrise-perms";
pub const COMMAND_NAME: &str = "lp";
pub const ADMIN_PERMISSION: &str = "sunrise.perms.admin";

#[must_use]
pub fn plugin_meta() -> PluginMeta {
    PluginMeta::new(PLUGIN_NAME, env!("CARGO_PKG_VERSION")).with_api_version(ApiVersion::new(8, 0))
}

pub struct SunrisePermsPlugin {
    meta: PluginMeta,
    service: Arc<PermsService>,
}

impl SunrisePermsPlugin {
    #[must_use]
    pub fn new() -> Self {
        Self {
            meta: plugin_meta(),
            service: Arc::new(PermsService::new()),
        }
    }

    #[must_use]
    pub fn service(&self) -> Arc<PermsService> {
        Arc::clone(&self.service)
    }
}

impl Default for SunrisePermsPlugin {
    fn default() -> Self {
        Self::new()
    }
}

fn scoped_config<'a>(server: &'a dyn ServerContext) -> ScopedConfigStore<'a> {
    ScopedConfigStore::new(server.config(), PLUGIN_NAME)
}

impl Plugin for SunrisePermsPlugin {
    fn meta(&self) -> &PluginMeta {
        &self.meta
    }

    fn on_enable(&mut self, ctx: &mut PluginContext<'_>) -> SdkResult<()> {
        {
            let config = ctx.config();
            if let Err(err) = self.service.load_from(&config) {
                ctx.logger()
                    .error(PLUGIN_NAME, &format!("failed to load permissions: {err}"));
                return Err(err);
            }
        }
        ctx.register_service(Arc::clone(&self.service))?;

        let join_service = Arc::clone(&self.service);
        ctx.subscribe::<PlayerJoinEvent>(EventPriority::Normal, move |event, server| {
            let mut name = String::new();
            server.with_player(event.player, &mut |player| {
                name = player.name().to_owned();
            });
            if !name.is_empty() && join_service.ensure_user(event.player, &name) {
                let config = scoped_config(server);
                if let Err(err) = join_service.persist(&config) {
                    server.logger().error(
                        PLUGIN_NAME,
                        &format!("failed to persist joined user: {err}"),
                    );
                }
            }
        });

        let quit_service = Arc::clone(&self.service);
        ctx.subscribe::<PlayerQuitEvent>(EventPriority::Normal, move |_event, server| {
            let config = scoped_config(server);
            if let Err(err) = quit_service.persist(&config) {
                server
                    .logger()
                    .error(PLUGIN_NAME, &format!("failed to save permissions: {err}"));
            }
        });

        let command_service = Arc::clone(&self.service);
        ctx.register_command(
            CommandSpec::new(COMMAND_NAME)
                .alias("luckperms")
                .alias("perms")
                .permission(ADMIN_PERMISSION)
                .description("Manage LuckPerms-compatible groups and permissions")
                .usage("/lp <creategroup|deletegroup|listgroups|group|user|check|reload>")
                .arg(ArgSpec::optional("arguments").with_type(ArgumentType::GreedyString)),
            Box::new(move |ctx, server, sink| {
                let is_admin = match &ctx.actor {
                    CommandActor::Console => true,
                    CommandActor::Player { player, .. } => {
                        command_service.has_admin(player.id)
                            || server
                                .permissions()
                                .has_permission(player.id, ADMIN_PERMISSION)
                            || server
                                .permissions()
                                .has_permission(player.id, "luckperms.*")
                    }
                    _ => false,
                };
                if !is_admin {
                    sink.send_message(&format!(
                        "You do not have permission to use /lp ({ADMIN_PERMISSION})."
                    ));
                    return CommandResult::Denied(ADMIN_PERMISSION.to_owned());
                }
                if ctx.args.is_empty() {
                    sink.send_message(
                        "Usage: /lp <creategroup|deletegroup|listgroups|group|user|check|reload>",
                    );
                    return CommandResult::Ok(Some("usage".to_owned()));
                }
                let config = scoped_config(server);
                let mut resolver = |name: &str| -> Option<PlayerRef> {
                    if let Some(id) = server.player_by_name(name) {
                        let canonical = server
                            .online_players()
                            .into_iter()
                            .find(|player| player.id == id)
                            .map_or_else(|| name.to_owned(), |player| player.name);
                        return Some(PlayerRef::new(id, canonical));
                    }
                    server.offline_player_by_name(name).map(|player| {
                        PlayerRef::new(player.id(), player.name().unwrap_or(name).to_owned())
                    })
                };
                let output = commands::dispatch(&command_service, ctx.args, &config, &mut resolver);
                for line in &output.messages {
                    sink.send_message(line);
                }
                if output.ok {
                    CommandResult::Ok(output.messages.last().cloned())
                } else {
                    CommandResult::Error(output.messages.join("; "))
                }
            }),
        )?;

        ctx.logger().info(PLUGIN_NAME, "enabled");
        Ok(())
    }

    fn on_disable(&mut self, ctx: &mut PluginContext<'_>) -> SdkResult<()> {
        let config = ctx.config();
        let result = self.service.persist(&config);
        ctx.logger().info(PLUGIN_NAME, "disabled");
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugin_meta_negotiates_api_version() {
        let meta = plugin_meta();
        assert_eq!(meta.name, PLUGIN_NAME);
        assert_eq!(meta.version, env!("CARGO_PKG_VERSION"));
        assert_eq!(meta.api_version, Some(ApiVersion::new(8, 0)));
        assert!(ApiVersion::new(8, 0).is_compatible_with(CURRENT_API_VERSION));
    }

    #[test]
    fn enable_and_disable_round_trip() {
        let mut host = LiveServerHost::new();
        let mut manager = PluginManager::new();
        assert!(
            manager
                .register(Box::new(SunrisePermsPlugin::new()))
                .is_ok()
        );
        assert!(manager.enable_plugin(PLUGIN_NAME, &mut host).is_ok());
        assert_eq!(manager.state(PLUGIN_NAME), Some(&PluginState::Enabled));
        assert!(host.services().contains::<PermsService>());
        assert!(manager.disable_plugin(PLUGIN_NAME, &mut host).is_ok());
        assert_eq!(manager.state(PLUGIN_NAME), Some(&PluginState::Disabled));
    }
}
