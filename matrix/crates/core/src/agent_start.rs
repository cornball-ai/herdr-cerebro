use crate::auth::Account;
use matrix_sdk::{
    RoomMemberships, RoomState,
    ruma::{
        RoomId, UserId,
        api::client::{room::create_room, state::get_state_events},
        serde::Raw,
    },
};
use serde_json::{Value, json};

pub const LIFECYCLE: &str = "ai.cornball.lifecycle";
const MEGOLM: &str = "m.megolm.v1.aes-sha2";

/// Create a new conversation, including when the user already has a DM with this bot.
impl Account {
    pub async fn new_agent_room(
        &self,
        bot: &str,
        name: &str,
        since: &str,
    ) -> Result<String, &'static str> {
        let peer = UserId::parse(bot).map_err(|_| "Invalid bot Matrix ID.")?;
        if self.client.user_id() == Some(&peer) {
            return Err("Choose a bot other than this account.");
        }
        let mut r = create_room::v3::Request::new();
        r.name = Some(name.to_owned());
        r.invite = vec![peer];
        for (ty, content) in [
            ("m.room.encryption", json!({"algorithm":MEGOLM})),
            ("m.room.join_rules", json!({"join_rule":"invite"})),
            (
                "m.room.history_visibility",
                json!({"history_visibility":"joined"}),
            ),
            (
                LIFECYCLE,
                json!({"state":"conversation","bot":bot,"title_format":1,"since":since}),
            ),
        ] {
            r.initial_state.push(
                Raw::from_json_string(
                    json!({"type":ty,"state_key":"","content":content}).to_string(),
                )
                .map_err(|_| "Could not prepare the room.")?,
            );
        }
        r.power_level_content_override = Some(
            Raw::from_json_string(
                json!({"events":{
                    "org.matrix.msc4332.commands":0,"m.bot.commands":0,(LIFECYCLE):0
                }})
                .to_string(),
            )
            .map_err(|_| "Could not prepare room permissions.")?,
        );
        self.client.create_room(r).await.map(|room| room.room_id().to_string())
            .map_err(|_| "The homeserver did not confirm room creation. Check your conversation list before retrying.")
    }

    pub async fn first_agent_message(
        &self,
        id: &str,
        bot: &str,
        text: &str,
        current: impl Fn() -> bool,
    ) -> Result<String, &'static str> {
        self.first_agent_message_with_model(id,bot,text,None,current).await
    }

    pub async fn first_agent_message_with_model(
        &self,
        id: &str,
        bot: &str,
        text: &str,
        model: Option<&str>,
        current: impl Fn() -> bool,
    ) -> Result<String, &'static str> {
        let peer = UserId::parse(bot).map_err(|_| "Invalid bot Matrix ID.")?;
        let owner = self.client.user_id().ok_or("Sign in again.")?;
        let id = RoomId::parse(id).map_err(|_| "Invalid room ID.")?;
        let room = self
            .client
            .get_room(&id)
            .filter(|r| r.state() == RoomState::Joined)
            .ok_or("The room is still syncing. Retry in a moment.")?;
        let mut joined = false;
        for _ in 0..24 {
            if !current() {
                return Err("The sending account changed.");
            }
            let members = room
                .members(RoomMemberships::JOIN)
                .await
                .map_err(|_| "Could not check membership.")?;
            if members.iter().any(|m| m.user_id() == peer) {
                joined = true;
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        }
        if !joined {
            return Err("The bot has not joined yet. Retry to send in this room.");
        }
        if !room
            .latest_encryption_state()
            .await
            .map_err(|_| "Could not confirm encryption.")?
            .is_encrypted()
        {
            return Err("The room does not have confirmed encryption.");
        }
        // Fetch the current audience from the homeserver before sharing the first prompt.
        let response = self
            .client
            .send(get_state_events::v3::Request::new(id.clone()))
            .await
            .map_err(|_| "Could not check the room state.")?;
        let events: Vec<Value> = response
            .room_state
            .iter()
            .map(|e| serde_json::from_str(e.json().get()))
            .collect::<Result<_, _>>()
            .map_err(|_| "Unreadable room state.")?;
        if !private_topic(&events, id.as_str(), owner.as_str(), bot) {
            return Err("The room no longer has the expected private audience.");
        }
        let encryption = self.client.encryption();
        let can_receive = || async {
            let devices = encryption
                .get_user_devices(&peer)
                .await
                .map_err(|_| "Could not check the bot’s encryption devices.")?;
            Ok::<bool, &'static str>(devices.devices().any(|device| {
                !device.is_blacklisted()
                    && device.curve25519_key().is_some()
                    && device.ed25519_key().is_some()
            }))
        };
        if !can_receive().await? {
            encryption
                .request_user_identity(&peer)
                .await
                .map_err(|_| "Could not refresh the bot’s encryption keys.")?;
            if !can_receive().await? {
                return Err("Waiting for the bot’s encryption device. Retry in this room.");
            }
        }
        if !current() {
            return Err("The sending account changed.");
        }
        let txn = format!("first-{id}-prompt");
        let mut content = json!({"msgtype":"m.text","body":text,"ai.cornball.first_prompt":true});
        if let Some(command) = model {
            content["ai.cornball.first_prompt_model"] = json!(command);
        }
        let sent = room
            .send_raw(
                "m.room.message",
                content,
            )
            .with_transaction_id(txn.as_str().into())
            .await
            .map_err(|_| "Delivery was not confirmed. Retry in this room.")?;
        Ok(sent.response.event_id.to_string())
    }
}

fn private_topic(events: &[Value], room: &str, owner: &str, bot: &str) -> bool {
    let mut encryption = false;
    let mut marked = false;
    let mut invited_only = false;
    let mut history = false;
    let (mut own, mut agent) = (false, false);
    for e in events {
        if e.get("room_id").is_some_and(|id| id != room) {
            return false;
        }
        let content = &e["content"];
        let key = e["state_key"].as_str();
        match e["type"].as_str() {
            Some("m.room.tombstone") => return false,
            Some("m.room.create") if !content["type"].is_null() => return false,
            Some("m.room.join_rules") => {
                invited_only = key == Some("") && content["join_rule"] == "invite"
            }
            Some("m.room.history_visibility") => {
                history = key == Some("") && content["history_visibility"] == "joined"
            }
            Some("m.room.encryption") => {
                encryption = key == Some("") && content["algorithm"] == MEGOLM
            }
            Some(LIFECYCLE) => {
                marked = key == Some("")
                    && content["state"] == "conversation"
                    && content["bot"] == bot
                    && (e["sender"] == owner || e["sender"] == bot)
            }
            Some("m.room.member")
                if matches!(
                    content["membership"].as_str(),
                    Some("invite" | "join" | "knock")
                ) =>
            {
                if key == Some(owner) {
                    own = content["membership"] == "join";
                } else if key == Some(bot) {
                    agent = content["membership"] == "join";
                } else {
                    return false;
                }
            }
            _ => {}
        }
    }
    owner != bot && marked && own && agent && history && invited_only && encryption
}
