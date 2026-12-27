//! The everyday commands of a public server: spawn, homes, teleport requests and moderation.
//!
//! Vanilla has none of them, so clients have no translation for their messages: every text is
//! given in English and in French, and follows the language of the player who reads it.

use std::sync::{Arc, PoisonError};
use std::time::{Duration, Instant};

use pumpkin_config::EssentialsConfig;
use pumpkin_util::PermissionLvl;
use pumpkin_util::math::{position::BlockPos, vector2::Vector2, vector3::Vector3};
use pumpkin_util::permission::{Permission, PermissionDefault, PermissionRegistry};
use pumpkin_util::text::TextComponent;
use pumpkin_util::text::click::ClickEvent;
use pumpkin_util::text::color::NamedColor;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::command::CommandSource;
use crate::command::argument_builder::{ArgumentBuilder, argument, command};
use crate::command::argument_types::client_parsed::MessageArgumentType;
use crate::command::argument_types::core::string::StringArgumentType;
use crate::command::argument_types::entity::EntityArgumentType;
use crate::command::argument_types::game_profile::GameProfileArgumentType;
use crate::command::context::command_context::CommandContext;
use crate::command::node::dispatcher::CommandDispatcher;
use crate::command::node::{CommandExecutor, CommandExecutorResult};
use crate::command::suggestion::provider::{SuggestionProvider, SuggestionProviderResult};
use crate::command::suggestion::suggestions::SuggestionsBuilder;
use crate::data::SaveJSONConfiguration;
use crate::data::banlist_serializer::BannedPlayerEntry;
use crate::data::homes::Home;
use crate::entity::EntityBase;
use crate::entity::player::Player;
use crate::net::DisconnectReason;
use crate::plugin::api::events::player::player_teleport::TeleportCause;
use crate::server::Server;
use crate::world::World;

const DEFAULT_HOME: &str = "home";
const MAX_HOME_NAME: usize = 32;

/// A `/tpa` or `/tpahere` waiting for its answer.
pub struct TeleportRequest {
    from: Uuid,
    to: Uuid,
    /// The player who moves is the one who answers.
    here: bool,
    expires: Instant,
}

/// Whether this player reads French.
fn reads_french(player: &Player) -> bool {
    player.config.load().locale.starts_with("fr")
}

fn pick(french: bool, texts: [String; 2]) -> TextComponent {
    let [en, fr] = texts;
    TextComponent::text(if french { fr } else { en })
}

fn tell(player: &Player, color: NamedColor, texts: [String; 2]) {
    player.send_system_message(&pick(reads_french(player), texts).color_named(color));
}

fn in_french(source: &CommandSource) -> bool {
    source
        .as_player()
        .is_some_and(|player| reads_french(&player))
}

fn succeed(source: &CommandSource, texts: [String; 2]) -> CommandExecutorResult {
    let text = pick(in_french(source), texts).color_named(NamedColor::Green);
    source.send_feedback(text, false);
    Ok(1)
}

fn fail(source: &CommandSource, texts: [String; 2]) -> CommandExecutorResult {
    source.send_error(pick(in_french(source), texts));
    Ok(0)
}

/// Tells a muted player so, and returns whether the message must be dropped.
pub(crate) fn refuse_if_muted(server: &Server, player: &Player) -> bool {
    let muted = server
        .data
        .muted_player_list
        .read()
        .unwrap_or_else(PoisonError::into_inner);
    let Some(entry) = muted.get_entry(&player.gameprofile.id) else {
        return false;
    };
    let (en, fr) = entry.expires.map_or_else(Default::default, |expires| {
        let left = time_left(expires - OffsetDateTime::now_utc());
        (format!(" for {left}"), format!(" pendant {left}"))
    });
    let reason = if entry.reason.is_empty() {
        String::new()
    } else {
        format!(": {}", entry.reason)
    };
    tell(
        player,
        NamedColor::Red,
        [
            format!("You are muted{en}{reason}"),
            format!("Vous ne pouvez plus parler{fr}{reason}"),
        ],
    );
    true
}

/// `90` minutes as `1h 30m`.
fn time_left(duration: time::Duration) -> String {
    let mut seconds = duration.whole_seconds().max(1);
    let mut parts = Vec::new();
    for (name, size) in [("d", 86_400), ("h", 3_600), ("m", 60), ("s", 1)] {
        let count = seconds / size;
        seconds %= size;
        if count > 0 && parts.len() < 2 {
            parts.push(format!("{count}{name}"));
        }
    }
    parts.join(" ")
}

/// Reads `30s`, `10m`, `2h`, `7d` or `1w`, alone or together as in `1d12h`. `j` is a day too.
fn parse_duration(text: &str) -> Option<time::Duration> {
    let mut total = 0i64;
    let mut number = String::new();
    for c in text.chars() {
        if c.is_ascii_digit() {
            number.push(c);
            continue;
        }
        let size = match c.to_ascii_lowercase() {
            's' => 1,
            'm' => 60,
            'h' => 3_600,
            'd' | 'j' => 86_400,
            'w' => 604_800,
            _ => return None,
        };
        total = total.checked_add(number.parse::<i64>().ok()?.checked_mul(size)?)?;
        number.clear();
    }
    // Ten years, far from the last date that can be written.
    (number.is_empty() && (1..=315_360_000).contains(&total))
        .then(|| time::Duration::seconds(total))
}

fn world_of(server: &Server, dimension: &str) -> Option<Arc<World>> {
    let worlds = server.worlds.load();
    worlds
        .iter()
        .find(|world| world.dimension.minecraft_name == dimension)
        .cloned()
}

/// `/spawn`
struct SpawnExecutor;

impl CommandExecutor for SpawnExecutor {
    fn execute(&self, context: &CommandContext) -> CommandExecutorResult {
        let source = &context.source;
        let player = source.player_or_err()?;
        let world = source.server().find_respawn_dimension();
        let (pos, yaw, pitch) = {
            let info = world.level_info.load();
            (
                BlockPos::new(info.spawn_x, info.spawn_y, info.spawn_z),
                info.spawn_yaw,
                info.spawn_pitch,
            )
        };
        // The spawn block itself, or above the ground when something fills it.
        let free = [pos, pos.up()]
            .iter()
            .all(|pos| world.get_block_state(pos).collision_shapes.is_empty());
        let y = if free {
            pos.0.y
        } else {
            world.spawn_y_at(Vector2::new(pos.0.x, pos.0.z), pos.0.y)
        };
        let target = Vector3::new(
            f64::from(pos.0.x) + 0.5,
            f64::from(y),
            f64::from(pos.0.z) + 0.5,
        );
        player.teleport_with_cause(
            target,
            Some(yaw),
            Some(pitch),
            world,
            TeleportCause::Command,
        );
        succeed(
            source,
            [
                "Teleported to the spawn".into(),
                "Vous êtes au point d'apparition".into(),
            ],
        )
    }
}

/// The home named by the command, or `home`.
fn home_name(context: &CommandContext) -> String {
    StringArgumentType::get(context, "name")
        .unwrap_or(DEFAULT_HOME)
        .to_lowercase()
}

/// `/sethome [name]`
struct SetHomeExecutor {
    limit: usize,
}

impl CommandExecutor for SetHomeExecutor {
    fn execute(&self, context: &CommandContext) -> CommandExecutorResult {
        let source = &context.source;
        let player = source.player_or_err()?;
        let name = home_name(context);
        if name.len() > MAX_HOME_NAME {
            return fail(
                source,
                [
                    "This name is too long".into(),
                    "Ce nom est trop long".into(),
                ],
            );
        }
        let entity = player.get_entity();
        let position = entity.pos.load();
        let home = Home {
            dimension: player.world().dimension.minecraft_name.to_string(),
            position: [position.x, position.y, position.z],
            yaw: entity.yaw.load(),
            pitch: entity.pitch.load(),
        };
        let mut homes = source
            .server()
            .data
            .homes
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        if !homes.set(player.gameprofile.id, &name, home, self.limit) {
            drop(homes);
            let limit = self.limit;
            return fail(
                source,
                [
                    format!("You already have {limit} home(s). Delete one with /delhome"),
                    format!("Vous avez déjà {limit} maison(s). Supprimez-en une avec /delhome"),
                ],
            );
        }
        homes.save();
        drop(homes);
        succeed(
            source,
            [
                format!("Home \"{name}\" saved"),
                format!("Maison « {name} » enregistrée"),
            ],
        )
    }
}

fn no_home(source: &CommandSource, name: &str) -> CommandExecutorResult {
    fail(
        source,
        [
            format!("You have no home named \"{name}\". See /homes and /sethome"),
            format!("Vous n'avez pas de maison « {name} ». Voir /homes et /sethome"),
        ],
    )
}

/// `/home [name]`
struct HomeExecutor;

impl CommandExecutor for HomeExecutor {
    fn execute(&self, context: &CommandContext) -> CommandExecutorResult {
        let source = &context.source;
        let player = source.player_or_err()?;
        let name = home_name(context);
        let home = source
            .server()
            .data
            .homes
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&player.gameprofile.id, &name)
            .cloned();
        let Some(home) = home else {
            return no_home(source, &name);
        };
        let Some(world) = world_of(source.server(), &home.dimension) else {
            return fail(
                source,
                [
                    "The world of this home is not open".into(),
                    "Le monde de cette maison n'est pas ouvert".into(),
                ],
            );
        };
        let [x, y, z] = home.position;
        player.teleport_with_cause(
            Vector3::new(x, y, z),
            Some(home.yaw),
            Some(home.pitch),
            world,
            TeleportCause::Command,
        );
        succeed(
            source,
            [
                format!("Teleported to \"{name}\""),
                format!("Vous êtes à « {name} »"),
            ],
        )
    }
}

/// `/delhome [name]`
struct DeleteHomeExecutor;

impl CommandExecutor for DeleteHomeExecutor {
    fn execute(&self, context: &CommandContext) -> CommandExecutorResult {
        let source = &context.source;
        let player = source.player_or_err()?;
        let name = home_name(context);
        let mut homes = source
            .server()
            .data
            .homes
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        let removed = homes.remove(&player.gameprofile.id, &name);
        if removed {
            homes.save();
        }
        drop(homes);
        if !removed {
            return no_home(source, &name);
        }
        succeed(
            source,
            [
                format!("Home \"{name}\" deleted"),
                format!("Maison « {name} » supprimée"),
            ],
        )
    }
}

/// `/homes`
struct HomesExecutor;

impl CommandExecutor for HomesExecutor {
    fn execute(&self, context: &CommandContext) -> CommandExecutorResult {
        let source = &context.source;
        let player = source.player_or_err()?;
        let names = source
            .server()
            .data
            .homes
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .names(&player.gameprofile.id)
            .collect::<Vec<_>>()
            .join(", ");
        if names.is_empty() {
            return succeed(
                source,
                [
                    "You have no home yet. Save one with /sethome".into(),
                    "Vous n'avez pas encore de maison. Créez-en une avec /sethome".into(),
                ],
            );
        }
        succeed(
            source,
            [
                format!("Your homes: {names}"),
                format!("Vos maisons : {names}"),
            ],
        )
    }
}

struct HomeSuggestions;

impl SuggestionProvider for HomeSuggestions {
    fn suggest(
        &self,
        context: &CommandContext,
        builder: SuggestionsBuilder,
    ) -> SuggestionProviderResult {
        let names: Vec<String> = context.source.as_player().map_or_else(Vec::new, |player| {
            context
                .server()
                .data
                .homes
                .read()
                .unwrap_or_else(PoisonError::into_inner)
                .names(&player.gameprofile.id)
                .map(str::to_owned)
                .collect()
        });
        builder.filter_and_suggest_iter(names).build()
    }
}

/// `/tpa <player>` and `/tpahere <player>`
struct AskExecutor {
    here: bool,
    timeout: Duration,
}

impl CommandExecutor for AskExecutor {
    fn execute(&self, context: &CommandContext) -> CommandExecutorResult {
        let source = &context.source;
        let player = source.player_or_err()?;
        let target = EntityArgumentType::get_player(context, "player")?;
        let (from, to) = (player.gameprofile.id, target.gameprofile.id);
        if from == to {
            return fail(
                source,
                [
                    "You cannot ask yourself".into(),
                    "Vous ne pouvez pas vous le demander à vous-même".into(),
                ],
            );
        }
        {
            let mut requests = source
                .server()
                .teleport_requests
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let now = Instant::now();
            requests.retain(|request| request.expires > now && request.from != from);
            requests.push(TeleportRequest {
                from,
                to,
                here: self.here,
                expires: now + self.timeout,
            });
        }

        let name = &player.gameprofile.name;
        let french = reads_french(&target);
        let question = pick(
            french,
            if self.here {
                [
                    format!("{name} asks you to come. "),
                    format!("{name} vous demande de venir. "),
                ]
            } else {
                [
                    format!("{name} wants to teleport to you. "),
                    format!("{name} veut se téléporter à vous. "),
                ]
            },
        );
        let button = |command: &'static str, color, texts: [&str; 2]| {
            pick(french, texts.map(String::from))
                .color_named(color)
                .click_event(ClickEvent::RunCommand {
                    command: command.into(),
                })
        };
        target.send_system_message(
            &question
                .color_named(NamedColor::Yellow)
                .add_child(button(
                    "/tpaccept",
                    NamedColor::Green,
                    ["[/tpaccept]", "[/tpaccept]"],
                ))
                .add_child(TextComponent::text(" "))
                .add_child(button(
                    "/tpdeny",
                    NamedColor::Red,
                    ["[/tpdeny]", "[/tpdeny]"],
                )),
        );
        let (other, seconds) = (&target.gameprofile.name, self.timeout.as_secs());
        succeed(
            source,
            [
                format!("Request sent to {other}, valid for {seconds} seconds"),
                format!("Demande envoyée à {other}, valable {seconds} secondes"),
            ],
        )
    }
}

/// `/tpaccept` and `/tpdeny`, for the latest request or the one of a player
struct AnswerExecutor {
    accept: bool,
    named: bool,
}

impl CommandExecutor for AnswerExecutor {
    fn execute(&self, context: &CommandContext) -> CommandExecutorResult {
        let source = &context.source;
        let player = source.player_or_err()?;
        let server = source.server();
        let from = if self.named {
            let other = EntityArgumentType::get_player(context, "player")?;
            Some(other.gameprofile.id)
        } else {
            None
        };
        let request = {
            let mut requests = server
                .teleport_requests
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let now = Instant::now();
            requests.retain(|request| request.expires > now);
            requests
                .iter()
                .rposition(|request| {
                    request.to == player.gameprofile.id
                        && from.is_none_or(|from| from == request.from)
                })
                .map(|index| requests.remove(index))
        };
        let other = request
            .as_ref()
            .and_then(|request| server.get_player_by_uuid(request.from));
        let (Some(request), Some(other)) = (request, other) else {
            return fail(
                source,
                [
                    "No request is waiting for you".into(),
                    "Aucune demande ne vous attend".into(),
                ],
            );
        };

        let name = &player.gameprofile.name;
        let other_name = &other.gameprofile.name;
        if !self.accept {
            tell(
                &other,
                NamedColor::Red,
                [
                    format!("{name} refused your request"),
                    format!("{name} a refusé votre demande"),
                ],
            );
            return succeed(
                source,
                [
                    format!("You refused {other_name}"),
                    format!("Vous avez refusé {other_name}"),
                ],
            );
        }
        tell(
            &other,
            NamedColor::Green,
            [
                format!("{name} accepted your request"),
                format!("{name} a accepté votre demande"),
            ],
        );
        let (moving, place): (&Player, &Player) = if request.here {
            (player, &other)
        } else {
            (&other, player)
        };
        let entity = place.get_entity();
        moving.teleport_with_cause(
            entity.pos.load(),
            Some(entity.yaw.load()),
            Some(entity.pitch.load()),
            place.world(),
            TeleportCause::Command,
        );
        succeed(
            source,
            [
                format!("You accepted {other_name}"),
                format!("Vous avez accepté {other_name}"),
            ],
        )
    }
}

/// `/tpacancel`
struct CancelExecutor;

impl CommandExecutor for CancelExecutor {
    fn execute(&self, context: &CommandContext) -> CommandExecutorResult {
        let source = &context.source;
        let player = source.player_or_err()?.gameprofile.id;
        source
            .server()
            .teleport_requests
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|request| request.from != player);
        succeed(
            source,
            ["Request cancelled".into(), "Demande annulée".into()],
        )
    }
}

/// The `duration` argument: `Ok(None)` when the command has none.
fn duration(context: &CommandContext) -> Result<Option<time::Duration>, CommandExecutorResult> {
    let Ok(text) = StringArgumentType::get(context, "duration") else {
        return Ok(None);
    };
    parse_duration(text).map(Some).ok_or_else(|| {
        fail(
            &context.source,
            [
                format!("\"{text}\" is not a duration. Examples: 30m, 2h, 7d"),
                format!("« {text} » n'est pas une durée. Exemples : 30m, 2h, 7d"),
            ],
        )
    })
}

/// `/mute <player> [duration] [reason]`
struct MuteExecutor;

impl CommandExecutor for MuteExecutor {
    fn execute(&self, context: &CommandContext) -> CommandExecutorResult {
        let source = &context.source;
        let server = source.server();
        let targets = GameProfileArgumentType::get(context, "targets")?;
        let duration = match duration(context) {
            Ok(duration) => duration,
            Err(result) => return result,
        };
        let reason = StringArgumentType::get(context, "reason").unwrap_or_default();
        let length = duration.map(time_left);
        for profile in &targets {
            {
                let mut muted = server
                    .data
                    .muted_player_list
                    .write()
                    .unwrap_or_else(PoisonError::into_inner);
                muted.mute(BannedPlayerEntry::new(
                    profile,
                    source.name.clone(),
                    duration.map(|duration| OffsetDateTime::now_utc() + duration),
                    reason.to_owned(),
                ));
                muted.save();
            }
            if let Some(player) = server.get_player_by_uuid(profile.id) {
                refuse_if_muted(server, &player);
            }
            let name = &profile.name;
            let texts = length.as_ref().map_or_else(
                || [format!("{name} is muted"), format!("{name} est muet")],
                |length| {
                    [
                        format!("{name} is muted for {length}"),
                        format!("{name} est muet pendant {length}"),
                    ]
                },
            );
            source.send_feedback(pick(in_french(source), texts), true);
        }
        Ok(targets.len() as i32)
    }
}

/// `/unmute <player>`
struct UnmuteExecutor;

impl CommandExecutor for UnmuteExecutor {
    fn execute(&self, context: &CommandContext) -> CommandExecutorResult {
        let source = &context.source;
        let server = source.server();
        let mut count = 0;
        for profile in GameProfileArgumentType::get(context, "targets")? {
            let name = &profile.name;
            let unmuted = {
                let mut muted = server
                    .data
                    .muted_player_list
                    .write()
                    .unwrap_or_else(PoisonError::into_inner);
                let unmuted = muted.unmute(&profile.id);
                if unmuted {
                    muted.save();
                }
                unmuted
            };
            if !unmuted {
                fail(
                    source,
                    [
                        format!("{name} is not muted"),
                        format!("{name} n'est pas muet"),
                    ],
                )?;
                continue;
            }
            count += 1;
            if let Some(player) = server.get_player_by_uuid(profile.id) {
                tell(
                    &player,
                    NamedColor::Green,
                    [
                        "You can talk again".into(),
                        "Vous pouvez de nouveau parler".into(),
                    ],
                );
            }
            let texts = [
                format!("{name} can talk again"),
                format!("{name} peut de nouveau parler"),
            ];
            source.send_feedback(pick(in_french(source), texts), true);
        }
        Ok(count)
    }
}

/// `/tempban <player> <duration> [reason]`
struct TempBanExecutor;

impl CommandExecutor for TempBanExecutor {
    fn execute(&self, context: &CommandContext) -> CommandExecutorResult {
        let source = &context.source;
        let server = source.server();
        let targets = GameProfileArgumentType::get(context, "targets")?;
        let duration = match duration(context) {
            Ok(duration) => duration.unwrap_or_default(),
            Err(result) => return result,
        };
        let reason = StringArgumentType::get(context, "reason").unwrap_or("Banned by an operator.");
        let length = time_left(duration);
        for profile in &targets {
            {
                let mut banned = server
                    .data
                    .banned_player_list
                    .write()
                    .unwrap_or_else(PoisonError::into_inner);
                banned
                    .banned_players
                    .retain(|entry| entry.uuid != profile.id);
                banned.banned_players.push(BannedPlayerEntry::new(
                    profile,
                    source.name.clone(),
                    Some(OffsetDateTime::now_utc() + duration),
                    reason.to_owned(),
                ));
                banned.save();
            }
            if let Some(player) = server.get_player_by_uuid(profile.id) {
                let texts = [
                    format!("You are banned for {length}: {reason}"),
                    format!("Vous êtes banni pendant {length} : {reason}"),
                ];
                player.kick(
                    DisconnectReason::Kicked,
                    &pick(reads_french(&player), texts),
                );
            }
            let name = &profile.name;
            let texts = [
                format!("{name} is banned for {length}: {reason}"),
                format!("{name} est banni pendant {length} : {reason}"),
            ];
            source.send_feedback(pick(in_french(source), texts), true);
        }
        Ok(targets.len() as i32)
    }
}

/// `/warn <player> <reason>`
struct WarnExecutor;

impl CommandExecutor for WarnExecutor {
    fn execute(&self, context: &CommandContext) -> CommandExecutorResult {
        let source = &context.source;
        let targets = EntityArgumentType::get_players(context, "targets")?;
        let reason = StringArgumentType::get(context, "reason")?;
        for player in &targets {
            tell(
                player,
                NamedColor::Red,
                [
                    format!("Warning: {reason}"),
                    format!("Avertissement : {reason}"),
                ],
            );
            let name = &player.gameprofile.name;
            let texts = [
                format!("{name} was warned: {reason}"),
                format!("{name} a été averti : {reason}"),
            ];
            source.send_feedback(pick(in_french(source), texts), true);
        }
        Ok(targets.len() as i32)
    }
}

pub fn register(
    dispatcher: &mut CommandDispatcher,
    registry: &PermissionRegistry,
    config: &EssentialsConfig,
) {
    let start = |name: &'static str, description: &'static str, default| {
        let permission = format!("pumpkin:command.{name}");
        registry.register_permission_or_panic(Permission::new(&permission, description, default));
        command(name, description).requires(permission)
    };
    let everyone = || PermissionDefault::Allow;
    let moderators = || PermissionDefault::Op(PermissionLvl::Three);
    let name = || argument("name", StringArgumentType::SingleWord);
    let timeout = Duration::from_secs(config.teleport_request_seconds.max(1));
    let limit = config.max_homes;

    let commands = [
        start("spawn", "Teleports you to the spawn.", everyone()).executes(SpawnExecutor),
        start("sethome", "Saves where you are.", everyone())
            .executes(SetHomeExecutor { limit })
            .then(name().executes(SetHomeExecutor { limit })),
        start("home", "Teleports you to a home.", everyone())
            .executes(HomeExecutor)
            .then(name().suggests(HomeSuggestions).executes(HomeExecutor)),
        start("delhome", "Deletes a home.", everyone())
            .executes(DeleteHomeExecutor)
            .then(
                name()
                    .suggests(HomeSuggestions)
                    .executes(DeleteHomeExecutor),
            ),
        start("homes", "Lists your homes.", everyone()).executes(HomesExecutor),
        start("tpa", "Asks to teleport to a player.", everyone()).then(
            argument("player", EntityArgumentType::Player).executes(AskExecutor {
                here: false,
                timeout,
            }),
        ),
        start("tpahere", "Asks a player to come.", everyone()).then(
            argument("player", EntityArgumentType::Player).executes(AskExecutor {
                here: true,
                timeout,
            }),
        ),
        start("tpaccept", "Accepts a teleport request.", everyone())
            .executes(AnswerExecutor {
                accept: true,
                named: false,
            })
            .then(
                argument("player", EntityArgumentType::Player).executes(AnswerExecutor {
                    accept: true,
                    named: true,
                }),
            ),
        start("tpdeny", "Refuses a teleport request.", everyone())
            .executes(AnswerExecutor {
                accept: false,
                named: false,
            })
            .then(
                argument("player", EntityArgumentType::Player).executes(AnswerExecutor {
                    accept: false,
                    named: true,
                }),
            ),
        start("tpacancel", "Cancels your teleport request.", everyone()).executes(CancelExecutor),
        start("mute", "Stops a player from talking.", moderators()).then(
            argument("targets", GameProfileArgumentType)
                .executes(MuteExecutor)
                .then(
                    argument("duration", StringArgumentType::SingleWord)
                        .executes(MuteExecutor)
                        .then(argument("reason", MessageArgumentType).executes(MuteExecutor)),
                ),
        ),
        start("unmute", "Lets a player talk again.", moderators())
            .then(argument("targets", GameProfileArgumentType).executes(UnmuteExecutor)),
        start("tempban", "Bans a player for a time.", moderators()).then(
            argument("targets", GameProfileArgumentType).then(
                argument("duration", StringArgumentType::SingleWord)
                    .executes(TempBanExecutor)
                    .then(argument("reason", MessageArgumentType).executes(TempBanExecutor)),
            ),
        ),
        start("warn", "Warns a player.", moderators()).then(
            argument("targets", EntityArgumentType::Players)
                .then(argument("reason", MessageArgumentType).executes(WarnExecutor)),
        ),
    ];
    for command in commands {
        dispatcher.register(command);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_are_read_and_shown() {
        let seconds = |text| parse_duration(text).map(time::Duration::whole_seconds);
        assert_eq!(seconds("30s"), Some(30));
        assert_eq!(seconds("1d12h"), Some(129_600));
        assert_eq!(seconds("2J"), Some(172_800));
        for text in [
            "",
            "10",
            "h",
            "5x",
            "0s",
            "-1h",
            "99999999999999999999d",
            "9999w",
        ] {
            assert_eq!(seconds(text), None, "{text}");
        }
        assert_eq!(time_left(time::Duration::seconds(5_400)), "1h 30m");
        assert_eq!(time_left(time::Duration::ZERO), "1s");
    }
}
