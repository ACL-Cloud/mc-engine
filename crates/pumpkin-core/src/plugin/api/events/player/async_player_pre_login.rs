use pumpkin_macros::{Event, cancellable};
use pumpkin_util::text::TextComponent;
use std::net::SocketAddr;
use uuid::Uuid;

/// An asynchronous event that occurs when a connection attempts to pre-login.
#[cancellable]
#[derive(Event, Clone)]
#[event(writeback = "selective")]
pub struct AsyncPlayerPreLoginEvent {
    /// The player username.
    pub player_name: String,

    /// The player unique ID.
    pub player_uuid: Uuid,

    /// The remote IP address.
    pub ip_address: SocketAddr,

    /// The kick message if the connection is rejected.
    #[event(writable)]
    pub kick_message: TextComponent,

    /// The number of the connection, as in its packet events; 0 for a Bedrock client.
    pub connection_id: u64,

    /// The address the client asked for. Programs that forward players append their data to it.
    pub server_address: String,

    /// The unique ID a plugin vouches for. The client then does not have to prove its account.
    #[event(writable)]
    pub verified_uuid: Option<String>,

    /// The username that goes with `verified_uuid`.
    #[event(writable)]
    pub verified_name: Option<String>,

    /// The skin that goes with `verified_uuid`.
    #[event(writable)]
    pub textures: Option<String>,

    /// The signature of `textures`.
    #[event(writable)]
    pub textures_signature: Option<String>,
}
