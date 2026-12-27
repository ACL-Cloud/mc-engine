use bytes::Bytes;
use pumpkin_macros::{Event, cancellable};
use pumpkin_protocol::ConnectionState;
use pumpkin_util::version::{BedrockMinecraftVersion, JavaMinecraftVersion};
use std::sync::Arc;

use crate::entity::player::Player;

#[cancellable]
#[derive(Event, Clone)]
#[event(writeback = "selective")]
pub struct PacketReceivedEvent {
    pub player: Arc<Player>,
    #[event(writable)]
    pub packet_id: i32,
    #[event(writable)]
    pub payload: Bytes,
}

impl PacketReceivedEvent {
    pub const fn new(player: Arc<Player>, packet_id: i32, payload: Bytes) -> Self {
        Self {
            player,
            packet_id,
            payload,
            cancelled: false,
        }
    }
}

#[cancellable]
#[derive(Event, Clone)]
#[event(writeback = "selective")]
pub struct PacketSentEvent {
    pub player: Arc<Player>,
    #[event(writable)]
    pub packet_id: i32,
    #[event(writable)]
    pub payload: Bytes,
    pub packet: Arc<dyn std::any::Any + Send + Sync>,
    /// Sent right after this packet, even when it is cancelled.
    #[event(writable)]
    pub extra_packets: Vec<(i32, Bytes)>,
}

impl PacketSentEvent {
    pub fn new(
        player: Arc<Player>,
        packet_id: i32,
        payload: Bytes,
        packet: Arc<dyn std::any::Any + Send + Sync>,
    ) -> Self {
        Self {
            player,
            packet_id,
            payload,
            packet,
            extra_packets: Vec::new(),
            cancelled: false,
        }
    }

    /// For already serialized packets. `packet` is a placeholder (WIT needs one).
    pub fn new_raw(player: Arc<Player>, packet_id: i32, payload: Bytes) -> Self {
        struct RawPacket;
        Self::new(player, packet_id, payload, Arc::new(RawPacket))
    }
}

/// Play packets on their way to one player, shown together: asking once per packet costs a wait
/// per packet, which a busy connection cannot afford.
#[derive(Event, Clone)]
#[event(writeback = "selective")]
pub struct PacketsSentEvent {
    pub player: Arc<Player>,
    pub packets: Vec<(i32, Bytes)>,
    /// For each packet how many of `replacements` go in its place, 0 to drop it. A packet with a
    /// negative number or none goes as it is.
    #[event(writable)]
    pub replaced: Vec<i32>,
    /// What goes in place of the replaced packets, in the client's format and in their order.
    #[event(writable)]
    pub replacements: Vec<(i32, Bytes)>,
}

impl PacketsSentEvent {
    pub const fn new(player: Arc<Player>, packets: Vec<(i32, Bytes)>) -> Self {
        Self {
            player,
            packets,
            replaced: Vec::new(),
            replacements: Vec::new(),
        }
    }
}

/// A Java packet from a client below `CURRENT_MC_VERSION` before play, in the client's format.
#[cancellable]
#[derive(Event, Clone)]
#[event(writeback = "selective")]
pub struct JavaConnectionPacketReceivedEvent {
    pub connection_id: u64,
    pub version: JavaMinecraftVersion,
    pub state: ConnectionState,
    #[event(writable)]
    pub packet_id: i32,
    #[event(writable)]
    pub payload: Bytes,
    /// What the client would have answered, in the current format: the server handles these next.
    #[event(writable)]
    pub answers: Vec<(i32, Bytes)>,
}

impl JavaConnectionPacketReceivedEvent {
    pub const fn new(
        connection_id: u64,
        version: JavaMinecraftVersion,
        state: ConnectionState,
        packet_id: i32,
        payload: Bytes,
    ) -> Self {
        Self {
            connection_id,
            version,
            state,
            packet_id,
            payload,
            answers: Vec::new(),
            cancelled: false,
        }
    }
}

/// A Java packet to a client below `CURRENT_MC_VERSION` before play, in the current format.
/// The login encryption request and response are in the 26.3 format, which has the RSA fields.
#[cancellable]
#[derive(Event, Clone)]
#[event(writeback = "selective")]
pub struct JavaConnectionPacketSentEvent {
    pub connection_id: u64,
    pub version: JavaMinecraftVersion,
    pub state: ConnectionState,
    #[event(writable)]
    pub packet_id: i32,
    #[event(writable)]
    pub payload: Bytes,
    #[event(writable)]
    pub extra_packets: Vec<(i32, Bytes)>,
    /// What the client would have answered, in the current format: the server handles these next.
    #[event(writable)]
    pub answers: Vec<(i32, Bytes)>,
}

impl JavaConnectionPacketSentEvent {
    pub const fn new(
        connection_id: u64,
        version: JavaMinecraftVersion,
        state: ConnectionState,
        packet_id: i32,
        payload: Bytes,
    ) -> Self {
        Self {
            connection_id,
            version,
            state,
            packet_id,
            payload,
            extra_packets: Vec::new(),
            answers: Vec::new(),
            cancelled: false,
        }
    }
}

/// A Bedrock packet from a client on a non-current protocol before play, in the client's format.
#[cancellable]
#[derive(Event, Clone)]
#[event(writeback = "selective")]
pub struct BedrockConnectionPacketReceivedEvent {
    pub connection_id: u64,
    pub protocol_version: u32,
    pub version: BedrockMinecraftVersion,
    #[event(writable)]
    pub packet_id: i32,
    #[event(writable)]
    pub payload: Bytes,
}

impl BedrockConnectionPacketReceivedEvent {
    pub const fn new(
        connection_id: u64,
        protocol_version: u32,
        version: BedrockMinecraftVersion,
        packet_id: i32,
        payload: Bytes,
    ) -> Self {
        Self {
            connection_id,
            protocol_version,
            version,
            packet_id,
            payload,
            cancelled: false,
        }
    }
}

/// A Bedrock packet to a client on a non-current protocol before play, in the current server format.
#[cancellable]
#[derive(Event, Clone)]
#[event(writeback = "selective")]
pub struct BedrockConnectionPacketSentEvent {
    pub connection_id: u64,
    pub protocol_version: u32,
    pub version: BedrockMinecraftVersion,
    #[event(writable)]
    pub packet_id: i32,
    #[event(writable)]
    pub payload: Bytes,
    #[event(writable)]
    pub extra_packets: Vec<(i32, Bytes)>,
}

impl BedrockConnectionPacketSentEvent {
    pub const fn new(
        connection_id: u64,
        protocol_version: u32,
        version: BedrockMinecraftVersion,
        packet_id: i32,
        payload: Bytes,
    ) -> Self {
        Self {
            connection_id,
            protocol_version,
            version,
            packet_id,
            payload,
            extra_packets: Vec::new(),
            cancelled: false,
        }
    }
}
