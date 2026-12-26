//! Reads the vanilla `server.properties` file.
//!
//! The parser and the list of keys come from Luxurious 1.0.0 by stfox0001
//! (`pumpkin-config/src/server_files.rs`, GPL-3.0). Here the file only overrides settings of
//! `pumpkin.toml` for the keys it has, and it is never created nor written.

use std::{
    collections::BTreeMap,
    fmt::Display,
    fs,
    io::ErrorKind,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    num::NonZero,
    path::Path,
    str::FromStr,
};

use pumpkin_util::{Difficulty, GameMode, PermissionLvl, world_seed::Seed};

use crate::{MAX_VIEW_DISTANCE, PumpkinConfig};

const FILE_NAME: &str = "server.properties";

/// Keys of the vanilla file that change nothing here, with the vanilla default.
const NOT_SUPPORTED: &[(&str, &str)] = &[
    ("broadcast-rcon-to-ops", "true"),
    ("debug", "false"),
    ("enable-code-of-conduct", "false"),
    ("enable-command-block", "false"),
    ("enable-jmx-monitoring", "false"),
    ("enable-rcon", "false"),
    ("entity-broadcast-range-percentage", "100"),
    ("function-permission-level", "2"),
    ("generate-structures", "true"),
    ("generator-settings", "{}"),
    ("level-type", "minecraft:normal"),
    ("management-server-tls-enabled", "true"),
    ("management-server-tls-keystore", ""),
    ("management-server-tls-keystore-password", ""),
    ("max-chained-neighbor-updates", "1000000"),
    ("max-tick-time", "60000"),
    ("max-world-size", "29999984"),
    ("pause-when-empty-seconds", "60"),
    ("rate-limit", "0"),
    ("rcon.password", ""),
    ("rcon.port", "25575"),
    ("region-file-compression", "deflate"),
    ("resource-pack-id", ""),
    ("spawn-monsters", "true"),
    ("sync-chunk-writes", "true"),
    ("text-filtering-config", ""),
    ("text-filtering-version", "0"),
    ("use-native-transport", "true"),
];

/// Overrides `config` with the settings of the `server.properties` file in `dir`, if there is one.
///
/// Returns one message for each setting that was not applied. The caller prints them, as the
/// logger is only set up with the final configuration.
pub fn apply(dir: &Path, config: &mut PumpkinConfig) -> Vec<String> {
    match fs::read(dir.join(FILE_NAME)) {
        Ok(content) => apply_text(&String::from_utf8_lossy(&content), config),
        Err(error) if error.kind() == ErrorKind::NotFound => Vec::new(),
        Err(error) => vec![format!("Could not read {FILE_NAME}: {error}")],
    }
}

struct Properties {
    values: BTreeMap<String, String>,
    problems: Vec<String>,
}

impl Properties {
    fn text(&self, key: &str) -> Option<String> {
        self.values.get(key).cloned()
    }

    /// The value of `key` when `parse` accepts it. Unlike vanilla, a bad value is reported.
    fn read<T>(&mut self, key: &str, parse: impl Fn(&str) -> Option<T>) -> Option<T> {
        let raw = self.values.get(key)?.trim();
        if raw.is_empty() {
            return None;
        }
        let value = parse(raw);
        if value.is_none() {
            self.problems
                .push(format!("{FILE_NAME}: invalid value for `{key}`, ignored"));
        }
        value
    }

    fn set<T: FromStr>(&mut self, key: &str, target: &mut T) {
        if let Some(value) = self.read(key, |raw| raw.parse().ok()) {
            *target = value;
        }
    }

    fn set_bool(&mut self, key: &str, target: &mut bool) {
        if let Some(value) = self.bool(key) {
            *target = value;
        }
    }

    fn bool(&mut self, key: &str) -> Option<bool> {
        self.read(key, |raw| raw.to_ascii_lowercase().parse().ok())
    }

    fn set_text(&self, key: &str, target: &mut String) {
        if let Some(value) = self.text(key) {
            *target = value;
        }
    }

    fn set_list(&self, key: &str, target: &mut Vec<String>) {
        if let Some(value) = self.values.get(key) {
            *target = parse_csv_list(value);
        }
    }

    fn set_distance(&mut self, key: &str, min: u8, target: &mut NonZero<u8>) {
        if let Some(value) = self.read(key, |raw| raw.parse::<i64>().ok()) {
            let used = value.clamp(i64::from(min), i64::from(MAX_VIEW_DISTANCE));
            self.note_if(used != value, key, used);
            if let Some(used) = u8::try_from(used).ok().and_then(NonZero::new) {
                *target = used;
            }
        }
    }

    fn set_address(&mut self, host_key: &str, port_key: &str, target: &mut SocketAddr) {
        if let Some(host) = self.read(host_key, parse_host) {
            target.set_ip(host);
        }
        if let Some(port) = self.read(port_key, |raw| raw.parse().ok()) {
            target.set_port(port);
        }
    }

    fn note_if(&mut self, changed: bool, key: &str, used: impl Display) {
        if changed {
            self.problems.push(format!(
                "{FILE_NAME}: `{key}` is out of range, using {used}"
            ));
        }
    }
}

fn apply_text(text: &str, config: &mut PumpkinConfig) -> Vec<String> {
    let mut props = Properties {
        values: parse_properties(text),
        problems: Vec::new(),
    };
    apply_game(&mut props, config);
    apply_network(&mut props, config);

    for (key, default) in NOT_SUPPORTED {
        if props
            .text(key)
            .is_some_and(|value| value.trim() != *default)
        {
            props
                .problems
                .push(format!("{FILE_NAME}: `{key}` is not supported, ignored"));
        }
    }
    props.problems
}

fn apply_game(props: &mut Properties, config: &mut PumpkinConfig) {
    let basic = &mut config.basic;
    props.set_text("level-name", &mut basic.default_level_name);
    if let Some(seed) = props.read("level-seed", |raw| Some(Seed::from(raw))) {
        basic.seed = seed;
    }
    if let Some(difficulty) = props.read("difficulty", parse_difficulty) {
        basic.default_difficulty = difficulty;
    }
    if let Some(gamemode) = props.read("gamemode", parse_gamemode) {
        basic.default_gamemode = gamemode;
    }
    if let Some(level) = props.read("op-permission-level", parse_permission) {
        basic.op_permission_level = level;
    }
    if let Some(blocks) = props.read("spawn-protection", |raw| raw.parse::<i32>().ok()) {
        basic.spawn_protection = u32::try_from(blocks).unwrap_or(0);
    }
    if let Some(log_ips) = props.bool("log-ips") {
        basic.scrub_ips = !log_ips;
    }
    props.set("player-idle-timeout", &mut basic.player_idle_timeout);
    props.set_bool("force-gamemode", &mut basic.force_gamemode);
    props.set_bool("hardcore", &mut basic.hardcore);
    props.set_bool("allow-flight", &mut basic.allow_flight);
    props.set_bool("allow-nether", &mut basic.allow_nether);
    props.set_bool("white-list", &mut basic.white_list);
    props.set_bool("enforce-whitelist", &mut basic.enforce_whitelist);
    props.set_bool("accepts-transfers", &mut basic.accepts_transfers);
    props.set_list("initial-enabled-packs", &mut basic.initial_enabled_packs);
    props.set_list("initial-disabled-packs", &mut basic.initial_disabled_packs);

    let advanced = &mut config.advanced;
    props.set_bool("pvp", &mut advanced.pvp.enabled);
    props.set_bool(
        "broadcast-console-to-ops",
        &mut advanced.commands.broadcast_console_to_ops,
    );
    props.set_text("bug-report-link", &mut advanced.server_links.bug_report);

    let pack = &mut advanced.resource_pack.java;
    props.set_text("resource-pack", &mut pack.url);
    if props.text("resource-pack").is_some() {
        pack.enabled = !pack.url.is_empty();
    }
    props.set_text("resource-pack-sha1", &mut pack.sha1);
    props.set_text("resource-pack-prompt", &mut pack.prompt_message);
    props.set_bool("require-resource-pack", &mut pack.force);
}

fn apply_network(props: &mut Properties, config: &mut PumpkinConfig) {
    let networking = &mut config.advanced.networking;
    let java = &mut networking.java;
    props.set_address("server-ip", "server-port", &mut java.address);
    props.set_text("motd", &mut java.motd);
    props.set("max-players", &mut java.max_players);
    props.set_distance("view-distance", 2, &mut java.view_distance);
    props.set_distance("simulation-distance", 1, &mut java.simulation_distance);
    props.set_bool("enable-status", &mut java.enable_status);
    props.set_bool("hide-online-players", &mut java.hide_online_players);
    props.set_bool(
        "prevent-proxy-connections",
        &mut java.authentication.prevent_proxy_connections,
    );
    if let Some(threshold) = props.read("network-compression-threshold", |raw| {
        raw.parse::<i32>().ok()
    }) {
        java.compression.enabled = threshold >= 0;
        if let Ok(threshold) = u32::try_from(threshold) {
            java.compression.info.threshold = threshold;
        }
    }
    if let Some(online_mode) = props.bool("online-mode") {
        java.online_mode = online_mode;
        // Mojang's session check needs the encrypted login.
        java.encryption |= online_mode;
    }
    if let Some(signed_chat) = props.bool("enforce-secure-profile") {
        config.basic.allow_chat_reports = signed_chat;
    }
    // Vanilla ignores `enforce-secure-profile` without online mode as well.
    config.basic.allow_chat_reports &= java.online_mode;

    props.set_bool("enable-query", &mut networking.query.enabled);
    props.set_address("server-ip", "query.port", &mut networking.query.address);

    let management = &mut networking.management;
    props.set_bool("management-server-enabled", &mut management.enabled);
    props.set_address(
        "management-server-host",
        "management-server-port",
        &mut management.address,
    );
    props.set_text("management-server-secret", &mut management.secret);
    props.set_list(
        "management-server-allowed-origins",
        &mut management.allowed_origins,
    );
    props.set(
        "status-heartbeat-interval",
        &mut management.status_heartbeat_interval,
    );
}

fn parse_host(raw: &str) -> Option<IpAddr> {
    if raw.eq_ignore_ascii_case("localhost") {
        return Some(Ipv4Addr::LOCALHOST.into());
    }
    raw.parse().ok()
}

fn parse_difficulty(raw: &str) -> Option<Difficulty> {
    match raw.to_ascii_lowercase().as_str() {
        "peaceful" | "0" => Some(Difficulty::Peaceful),
        "easy" | "1" => Some(Difficulty::Easy),
        "normal" | "2" => Some(Difficulty::Normal),
        "hard" | "3" => Some(Difficulty::Hard),
        _ => None,
    }
}

fn parse_gamemode(raw: &str) -> Option<GameMode> {
    match raw.to_ascii_lowercase().as_str() {
        "survival" | "0" => Some(GameMode::Survival),
        "creative" | "1" => Some(GameMode::Creative),
        "adventure" | "2" => Some(GameMode::Adventure),
        "spectator" | "3" => Some(GameMode::Spectator),
        _ => None,
    }
}

fn parse_permission(raw: &str) -> Option<PermissionLvl> {
    match raw {
        "0" => Some(PermissionLvl::Zero),
        "1" => Some(PermissionLvl::One),
        "2" => Some(PermissionLvl::Two),
        "3" => Some(PermissionLvl::Three),
        "4" => Some(PermissionLvl::Four),
        _ => None,
    }
}

fn parse_csv_list(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .collect()
}

fn parse_properties(input: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    let lines = split_raw_lines(input);
    let mut i = 0;

    while i < lines.len() {
        let trimmed_start = trim_prop_leading_ws(lines[i]);
        if trimmed_start.is_empty()
            || trimmed_start.starts_with('#')
            || trimmed_start.starts_with('!')
        {
            i += 1;
            continue;
        }

        // Join logical lines with trailing odd backslash continuations.
        let mut logical = String::new();
        let mut current = trimmed_start;
        loop {
            let trailing_bs = count_trailing_backslashes(current);
            if trailing_bs % 2 == 1 {
                logical.push_str(&current[..current.len() - 1]);
                i += 1;
                if i < lines.len() {
                    current = trim_prop_leading_ws(lines[i]);
                } else {
                    break;
                }
            } else {
                logical.push_str(current);
                i += 1;
                break;
            }
        }

        if let Some((key, value)) = split_and_unescape_property(&logical)
            && !key.is_empty()
        {
            map.insert(key, value);
        }
    }

    map
}

fn split_raw_lines(input: &str) -> Vec<&str> {
    let mut lines = Vec::new();
    let bytes = input.as_bytes();
    let mut start = 0;
    let mut idx = 0;
    while idx < bytes.len() {
        if bytes[idx] == b'\r' {
            lines.push(&input[start..idx]);
            if idx + 1 < bytes.len() && bytes[idx + 1] == b'\n' {
                idx += 2;
            } else {
                idx += 1;
            }
            start = idx;
        } else if bytes[idx] == b'\n' {
            lines.push(&input[start..idx]);
            idx += 1;
            start = idx;
        } else {
            idx += 1;
        }
    }
    if start < bytes.len() {
        lines.push(&input[start..]);
    }
    lines
}

fn trim_prop_leading_ws(s: &str) -> &str {
    s.trim_start_matches([' ', '\t', '\x0C'])
}

fn count_trailing_backslashes(s: &str) -> usize {
    s.bytes().rev().take_while(|&b| b == b'\\').count()
}

fn split_and_unescape_property(line: &str) -> Option<(String, String)> {
    let chars: Vec<char> = line.chars().collect();
    let mut idx = 0;

    // Parse key until unescaped '=', ':', or property whitespace.
    let mut key = String::new();
    while idx < chars.len() {
        let ch = chars[idx];
        if ch == '\\' {
            idx = decode_prop_escape(&chars, idx + 1, &mut key);
        } else if matches!(ch, '=' | ':' | ' ' | '\t' | '\x0C') {
            break;
        } else {
            key.push(ch);
            idx += 1;
        }
    }

    // Skip whitespace after key, then optional '=' or ':', then whitespace.
    while idx < chars.len() && matches!(chars[idx], ' ' | '\t' | '\x0C') {
        idx += 1;
    }
    if idx < chars.len() && matches!(chars[idx], '=' | ':') {
        idx += 1;
        while idx < chars.len() && matches!(chars[idx], ' ' | '\t' | '\x0C') {
            idx += 1;
        }
    }

    // Parse value with escapes.
    let mut value = String::new();
    while idx < chars.len() {
        let ch = chars[idx];
        if ch == '\\' {
            idx = decode_prop_escape(&chars, idx + 1, &mut value);
        } else {
            value.push(ch);
            idx += 1;
        }
    }

    let trimmed_key = key.trim().to_string();
    if trimmed_key.is_empty() {
        None
    } else {
        Some((trimmed_key, value))
    }
}

fn decode_prop_escape(chars: &[char], idx: usize, out: &mut String) -> usize {
    let Some(&next) = chars.get(idx) else {
        out.push('\\');
        return idx;
    };
    match next {
        't' => {
            out.push('\t');
            idx + 1
        }
        'n' => {
            out.push('\n');
            idx + 1
        }
        'r' => {
            out.push('\r');
            idx + 1
        }
        'f' => {
            out.push('\x0C');
            idx + 1
        }
        'u' => {
            if let Some(code) = parse_hex4(chars, idx + 1) {
                let mut next_idx = idx + 5;
                // Handle UTF-16 surrogate pairs (\uD800..\uDBFF followed by \uDC00..\uDFFF).
                if (0xD800..=0xDBFF).contains(&code)
                    && chars.get(next_idx) == Some(&'\\')
                    && chars.get(next_idx + 1) == Some(&'u')
                    && let Some(low) = parse_hex4(chars, next_idx + 2)
                    && (0xDC00..=0xDFFF).contains(&low)
                {
                    let combined = 0x10000 + ((code - 0xD800) << 10) + (low - 0xDC00);
                    if let Some(ch) = char::from_u32(combined) {
                        out.push(ch);
                        next_idx += 6;
                        return next_idx;
                    }
                }
                if let Some(ch) = char::from_u32(code) {
                    out.push(ch);
                } else {
                    out.push(char::REPLACEMENT_CHARACTER);
                }
                next_idx
            } else {
                out.push('u');
                idx + 1
            }
        }
        other => {
            out.push(other);
            idx + 1
        }
    }
}

fn parse_hex4(chars: &[char], start: usize) -> Option<u32> {
    if start + 4 > chars.len() {
        return None;
    }
    let mut val = 0u32;
    for &c in &chars[start..start + 4] {
        val = (val << 4) | c.to_digit(16)?;
    }
    Some(val)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_vanilla_file_overrides_only_the_keys_it_has() {
        let mut config = PumpkinConfig::default();
        config.basic.allow_end = false;
        let problems = apply_text(
            "#Minecraft server properties\r\n\
             server-port=25580\r\n\
             motd=\\u00a7aCaf\\u00e9 \\: ouvert\r\n\
             max-players = 12\n\
             difficulty=hard\n\
             gamemode=creative\n\
             level-seed=\n\
             online-mode=false\n\
             enforce-secure-profile=true\n\
             network-compression-threshold=-1\n\
             view-distance=200\n\
             player-idle-timeout=5\n\
             hide-online-players=true\n",
            &mut config,
        );

        let java = &config.advanced.networking.java;
        assert_eq!(java.address.to_string(), "0.0.0.0:25580");
        assert_eq!(java.motd, "\u{a7}aCaf\u{e9} : ouvert");
        assert_eq!(java.max_players, 12);
        assert_eq!(java.view_distance.get(), MAX_VIEW_DISTANCE);
        assert!(!java.online_mode && !java.compression.enabled);
        assert!(java.hide_online_players && java.enable_status);
        assert_eq!(config.basic.default_difficulty, Difficulty::Hard);
        assert_eq!(config.basic.default_gamemode, GameMode::Creative);
        assert_eq!(config.basic.player_idle_timeout, 5);
        assert!(!config.basic.allow_chat_reports);
        // Not in the file: `pumpkin.toml` keeps deciding.
        assert!(!config.basic.allow_end);
        assert!(config.advanced.pvp.enabled);
        assert_eq!(problems.len(), 1, "{problems:?}");
    }

    #[test]
    fn bad_and_unsupported_values_are_reported_and_ignored() {
        let mut config = PumpkinConfig::default();
        let problems = apply_text(
            "server-port=99999\npvp=maybe\nenable-rcon=true\nspawn-monsters=true\n",
            &mut config,
        );
        assert_eq!(config.advanced.networking.java.address.port(), 25565);
        assert!(config.advanced.pvp.enabled);
        assert_eq!(problems.len(), 3, "{problems:?}");
    }

    #[test]
    fn online_mode_turns_encryption_on() {
        let mut config = PumpkinConfig::default();
        config.advanced.networking.java.online_mode = false;
        config.advanced.networking.java.encryption = false;
        assert!(apply_text("online-mode=true", &mut config).is_empty());
        crate::LoadConfiguration::validate(&config);
        assert!(config.advanced.networking.java.encryption);
    }

    #[test]
    fn a_missing_file_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = PumpkinConfig::default();
        assert!(apply(dir.path(), &mut config).is_empty());
        assert!(!dir.path().join(FILE_NAME).exists());
    }

    #[test]
    fn values_may_span_lines_and_use_any_separator() {
        let values = parse_properties("a = one \\\n   two\n!no\nb:x=y\nc value\n");
        assert_eq!(values["a"], "one two");
        assert_eq!(values["b"], "x=y");
        assert_eq!(values["c"], "value");
    }
}
