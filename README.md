# sunrise-perms

sunrise-perms is an independent Rust implementation for Sunrise SDK 8.1.2, with zero upstream Java code.

## Clean-room notice

This project is a clean-room Rust implementation targeting the Sunrise SDK 8.1.2 API. It contains zero upstream Java code and does not copy, translate, link, or depend on any upstream Java plugin, LuckPerms source, or Bukkit/Paper classes. It implements LuckPerms-compatible concepts (groups, inheritance, weights, prefix/suffix meta, and world-scoped or wildcard permission nodes) from scratch.

## Features

- Groups with weight, cycle-safe parent inheritance, prefix/suffix/meta, and permission nodes.
- Users keyed by UUID with cached username, primary group, parent groups, and permission nodes.
- Positive and negative nodes, wildcard matching (`*`, `foo.*`), and optional world scoping.
- Deterministic resolution: direct user nodes beat inherited groups; higher-weight groups beat lower-weight groups; exact and more-specific wildcard nodes beat broader wildcards; matching world-scoped nodes beat global nodes at equal specificity; negative nodes win at equal specificity; unresolved checks return `Tristate::Undefined` (fail-closed).
- Automatic `default` group (weight 0).
- State persisted through the SDK `ConfigStore` (`state.json` within the plugin namespace); no direct filesystem access.
- `SunrisePermsPlugin` registers `PermsService` (implements `PermissionProvider`) in the SDK `ServiceRegistry`.
- `/lp` command with aliases `/luckperms` and `/perms`, gated by `sunrise.perms.admin` (or `luckperms.*`).

## Commands

- `/lp creategroup <name> [weight]`
- `/lp deletegroup <name>`
- `/lp listgroups`
- `/lp group <group> permission set <node> [true|false] [world]`
- `/lp group <group> permission unset <node> [world]`
- `/lp group <group> parent add <parent>` / `remove <parent>`
- `/lp group <group> meta setprefix <prefix>` / `setsuffix <suffix>`
- `/lp group <group> info`
- `/lp user <player> parent add <group>` / `remove <group>` / `set <group>`
- `/lp user <player> permission set <node> [true|false] [world]`
- `/lp user <player> info`
- `/lp check <player> <node> [world]`
- `/lp reload`

## License

PolyForm Shield License 1.0.0. See [LICENSE](LICENSE).

## Quick start

```sh
cargo test --locked --all-targets
cargo clippy --locked --all-targets -- -D warnings
sunrise-plugin check .
sunrise-plugin sim . --scenario sim.toml
sunrise-plugin bench . --ticks 5 --events-per-tick 4
```
