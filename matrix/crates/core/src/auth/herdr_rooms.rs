use super::*;
use crate::activity::PreviewBody;
use crate::agent_cards::Block;
use matrix_sdk::ruma::events::room::message::RoomMessageEventContent;
use serde_json::{Value, json};

/// Prepare only a disposable GUI test profile in its own D-Bus keyring.
#[tokio::test]
#[ignore = "requires the private single-window QA home, TLS proxy and Matrix server"]
async fn cerebro_window_seed() {
    use matrix_sdk::ruma::api::client::uiaa;
    let root = std::path::PathBuf::from(std::env::var_os("CEREBRO_QA_DIR").expect("QA root"));
    let url = std::fs::read_to_string(root.join("tls-url")).expect("fixture URL");
    assert!(url.starts_with("https://127.0.0.1:"));
    assert_eq!(std::env::var_os("XDG_DATA_HOME").map(std::path::PathBuf::from), Some(root.join("data")));
    let http = matrix_sdk::reqwest::Client::new();
    let mut accounts = Vec::new();
    let mut tasks = Vec::new();
    for label in ["reader", "alex", "agent"] {
        let name = format!("{label}{}", Uuid::new_v4().simple());
        let password = Uuid::new_v4().to_string();
        let registration = format!("{url}/_matrix/client/v3/register");
        let mut data = json!({"username":name,"password":password,"inhibit_login":true});
        let request = |p: &Value| http.post(&registration).header("Content-Type","application/json").body(p.to_string());
        let challenge = checked(request(&data).send().await, "registration request");
        if !challenge.status().is_success() {
            let challenge = json_response(challenge).await;
            data["auth"] = json!({"type":"m.login.registration_token","token":"local-herdr-fixture",
                "session":challenge["session"]});
            checked(checked(request(&data).send().await, "register").error_for_status(),"registered");
        }
        let account = if label == "reader" {
            let keyring = secrets::SessionStore::new("cerebro.single-window-fixture.probe");
            keyring.save(Zeroizing::new("test".into())).await.expect("fixture keyring write");
            assert_eq!(keyring.load().await.expect("fixture keyring read").as_deref().map(|s| s.as_str()), Some("test"));
            keyring.delete().await.expect("fixture keyring cleanup");
            let operator = login_password(url.clone(), name.clone(), Zeroizing::new(password.clone()))
                .await.expect("login to disposable desktop keyring");
            if let Err(err) = operator.client.encryption().bootstrap_cross_signing(None).await {
                let challenge = err.as_uiaa_response().expect("identity challenge");
                let mut auth = uiaa::Password::new(uiaa::UserIdentifier::Matrix(
                    uiaa::MatrixUserIdentifier::new(name)), password);
                auth.session = challenge.session.clone();
                checked(operator.client.encryption().bootstrap_cross_signing(Some(uiaa::AuthData::Password(auth))).await,
                    "complete identity setup");
            }
            operator
        } else {
            let store = root.join(&name);
            let peer = checked(Client::builder().homeserver_url(&url)
                .sqlite_store(&store, Some(&Uuid::new_v4().to_string())).build().await, "peer store");
            checked(peer.matrix_auth().login_username(name, &password).await, "peer login");
            Account::new(peer, store, secrets::SessionStore::new("cerebro.fixture.unused"), Arc::new(Mutex::new(())))
        };
        tasks.push(sync(&account));
        accounts.push(account);
    }
    let me = &accounts[0];
    let mut facts = json!({"owner":me.user_id(),"device":me.client.device_id().unwrap().as_str()});
    for (slot, name, body, peer) in [
        ("human", "Human window test", "From Alex through encrypted Matrix.", &accounts[1]),
        ("agent", "Bound window test", "The bound task is ready.", &accounts[2]),
    ] {
        let mut req = create_room::v3::Request::new();
        req.name = Some(name.into());
        req.is_direct = true;
        req.invite = vec![me.client.user_id().unwrap().to_owned()];
        req.initial_state = vec![checked(Raw::new(&InitialStateEvent::new(Default::default(),
            RoomEncryptionEventContent::with_recommended_defaults())), "encryption state").cast()];
        let room = checked(peer.client.create_room(req).await, "create room");
        checked(me.client.join_room_by_id(room.room_id()).await, "join room");
        wait_for_room(me, room.room_id()).await;
        wait_for_room(peer, room.room_id()).await;
        let id = room.room_id().to_string();
        peer.client.encryption().wait_for_e2ee_initialization_tasks().await;
        room.sync_members().await.expect("peer can resolve membership");
        let response = room.send(RoomMessageEventContent::text_plain(body)).await
            .unwrap_or_else(|error| panic!("send fixture message: {error}"));
        let wire = json_response(checked(http.get(format!("{url}/_matrix/client/v3/rooms/{id}/event/{}",response.response.event_id))
            .bearer_auth(me.client.access_token().unwrap()).send().await, "check wire")).await;
        assert_eq!(wire["type"], "m.room.encrypted");
        checked(tokio::time::timeout(Duration::from_secs(60), async {
            while !me.room_previews(std::slice::from_ref(&id)).await.iter()
                .any(|p| p.body == PreviewBody::Text(body.to_owned())) {
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        }).await, "receiver decrypted the message");
        facts[slot] = id.into();
    }
    std::fs::write(root.join("matrix-facts.json"), facts.to_string()).expect("write nonsecret bindings");
    for task in tasks { task.abort(); }
}

async fn json_response(response: matrix_sdk::reqwest::Response) -> Value {
    checked(
        serde_json::from_slice(&checked(response.bytes().await, "response body")),
        "response JSON",
    )
}

#[tokio::test]
#[ignore = "requires the closed, disposable single-window client after a GUI send"]
async fn cerebro_window_check_sent_message() {
    let root = std::path::PathBuf::from(std::env::var_os("CEREBRO_QA_DIR").expect("QA root"));
    assert_eq!(std::env::var_os("XDG_DATA_HOME").map(std::path::PathBuf::from), Some(root.join("data")));
    let facts: Value = serde_json::from_slice(&std::fs::read(root.join("matrix-facts.json")).unwrap()).unwrap();
    let url = std::fs::read_to_string(root.join("tls-url")).unwrap();
    assert!(url.starts_with("https://127.0.0.1:"));
    let account = super::restore().await.unwrap().expect("fixture account");
    assert_eq!(facts["owner"], account.user_id());
    let room_id = facts["human"].as_str().unwrap().to_owned();
    let wire = json_response(checked(matrix_sdk::reqwest::Client::new()
        .get(format!("{url}/_matrix/client/v3/rooms/{room_id}/messages?dir=b&limit=20"))
        .bearer_auth(account.client.access_token().unwrap()).send().await, "read GUI send")).await;
    let encrypted: Vec<_> = wire["chunk"].as_array().unwrap().iter().filter(|event|
        event["type"] == "m.room.encrypted" && event["sender"] == facts["owner"]).collect();
    assert_eq!(encrypted.len(), 1, "one outgoing encrypted event from this account");
    let preview = account.room_previews(&[room_id]).await;
    assert!(preview.iter().any(|entry| entry.own && entry.body == PreviewBody::Text("hello matrix".into())));
}

#[tokio::test]
#[ignore = "requires two saved disposable accounts and the isolated desktop keyring"]
async fn cerebro_window_background_sync_preserves_selection() {
    let root = std::path::PathBuf::from(std::env::var_os("CEREBRO_QA_DIR").expect("QA root"));
    assert_eq!(std::env::var_os("XDG_DATA_HOME").map(std::path::PathBuf::from), Some(root.join("data")));
    let accounts = saved_accounts().expect("saved fixtures");
    assert!(accounts.len() >= 2);
    assert!(accounts.iter().all(|account| account.user_id.ends_with(":cerebro-window.invalid")));
    let selected = restore_account(&accounts[0].id).await.expect("select foreground fixture");
    let idle = open_saved_account(&accounts[1].id).await.expect("restore background fixture");
    let path = AuthContext::application().unwrap().data_dir;
    let active = || super::accounts::read(&path).unwrap().unwrap().launch().unwrap().to_string();
    assert_eq!(active(), selected.id());
    idle.select().expect("user switches to an already loaded account");
    assert_eq!(active(), idle.id());
    let wanted = idle.id();
    drop(idle);
    drop(selected);
    let restored = restore().await.expect("cold restore").expect("active account");
    assert_eq!(restored.id(), wanted);
}

#[tokio::test]
#[ignore = "requires a disposable loopback Tuwunel with server_name herdr-rooms.invalid"]
async fn herdr_encrypted_human_preview_and_card() {
    let port: u16 = std::env::var("HERDR_TEST_PORT")
        .expect("fixture port")
        .parse()
        .expect("port");
    let url = format!("http://127.0.0.1:{port}");
    let http = matrix_sdk::reqwest::Client::builder()
        .redirect(matrix_sdk::reqwest::redirect::Policy::none())
        .build()
        .expect("client");
    let root = std::env::temp_dir().join(format!("herdr-e2ee-{}", Uuid::new_v4()));
    let mut accounts = Vec::new();
    for prefix in ["alice", "bob"] {
        let name = format!("{prefix}{}", Uuid::new_v4().simple());
        let pwd = Uuid::new_v4().to_string();
        let register = format!("{url}/_matrix/client/v3/register");
        let params = json!({"username":name,"password":pwd,"inhibit_login":true});
        let send = |p: &Value| {
            http.post(&register)
                .header("Content-Type", "application/json")
                .body(p.to_string())
        };
        let initial = checked(send(&params).send().await, "register start");
        let created: Value = if initial.status().is_success() {
            json_response(initial).await
        } else {
            let challenge = json_response(initial).await;
            let mut params = params;
            params["auth"] = json!({"type":"m.login.registration_token",
                "token":"local-herdr-fixture","session":challenge["session"]});
            let resp = checked(send(&params).send().await, "register fixture");
            json_response(checked(resp.error_for_status(), "registration status")).await
        };
        assert_eq!(
            created["user_id"].as_str(),
            Some(format!("@{name}:herdr-rooms.invalid").as_str())
        );
        let path = root.join(prefix);
        let client = checked(
            Client::builder()
                .homeserver_url(&url)
                .sqlite_store(&path, Some(&Uuid::new_v4().to_string()))
                .build()
                .await,
            "fixture store",
        );
        checked(
            client.matrix_auth().login_username(&name, &pwd).await,
            "fixture login",
        );
        accounts.push(Account::new(
            client,
            path,
            secrets::SessionStore::new("herdr.fixture.unused"),
            Arc::new(Mutex::new(())),
        ));
    }
    let (alice, bob) = (&accounts[0], &accounts[1]);
    let a_sync = sync(alice);
    let b_sync = sync(bob);
    let mut req = create_room::v3::Request::new();
    req.is_direct = true;
    req.invite = vec![bob.client.user_id().expect("Bob").to_owned()];
    req.initial_state = vec![
        checked(
            Raw::new(&InitialStateEvent::new(
                Default::default(),
                RoomEncryptionEventContent::with_recommended_defaults(),
            )),
            "encryption",
        )
        .cast(),
    ];
    let room = checked(alice.client.create_room(req).await, "encrypted DM");
    checked(bob.client.join_room_by_id(room.room_id()).await, "join DM");
    wait_for_room(alice, room.room_id()).await;
    wait_for_room(bob, room.room_id()).await;
    let id = room.room_id().to_string();
    let body = format!("Human preview {}", Uuid::new_v4());
    let sent = checked(
        room.send(RoomMessageEventContent::text_plain(&body)).await,
        "send DM",
    );
    let wire = json_response(checked(
        http.get(format!(
            "{url}/_matrix/client/v3/rooms/{id}/event/{}",
            sent.response.event_id
        ))
        .bearer_auth(bob.client.access_token().expect("test token"))
        .send()
        .await,
        "raw event",
    ))
    .await;
    assert_eq!(wire["type"], "m.room.encrypted");
    assert!(!wire.to_string().contains(&body));
    checked(
        tokio::time::timeout(Duration::from_secs(60), async {
            loop {
                if bob
                    .room_previews(std::slice::from_ref(&id))
                    .await
                    .iter()
                    .any(|p| {
                        p.room == id
                            && p.sender == alice.user_id()
                            && !p.own
                            && p.body == PreviewBody::Text(body.clone())
                    })
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        })
        .await,
        "decrypted preview of incoming human message",
    );
    // Reopening a participant's DM from this room must not create another.
    // A second DM is deliberately created here only to exercise the tie-break.
    let peer = bob.user_id();
    let before = alice.client.joined_rooms().len();
    assert_eq!(alice.start_dm_from(&peer, Some(&id)).await.unwrap(), id);
    assert_eq!(alice.client.joined_rooms().len(), before);
    let duplicate = checked(
        alice.client.create_dm(bob.client.user_id().unwrap()).await,
        "fixture duplicate DM",
    );
    assert_ne!(duplicate.room_id(), room.room_id());
    checked(bob.client.join_room_by_id(duplicate.room_id()).await, "join duplicate");
    wait_for_room(alice, duplicate.room_id()).await;
    wait_for_room(bob, duplicate.room_id()).await;
    assert_eq!(alice.start_dm_from(&peer, Some(&id)).await.unwrap(), id);
    assert_eq!(alice.client.joined_rooms().len(), before + 1);
    let msg = json!({"msgtype":"m.notice","body":"Read settings",
        "ai.cornball.agent":{"v":1,"kind":"tool","tool_call_id":"fixture","title":"Read settings",
            "status":"completed","output":"preview enabled"}});
    checked(
        room.send_raw("m.room.message", msg).await,
        "encrypted tool event",
    );
    bob.select_room(Some(&id));
    let updates = bob.conversation_updates(id, 1);
    tokio::pin!(updates);
    checked(
        tokio::time::timeout(Duration::from_secs(60), async {
            while let Some(s) = updates.next().await {
                if s.messages.iter().any(|m| {
                    matches!(m.agent_blocks.as_slice(),
                [Block::Card { title, details, .. }] if title == "Read settings" &&
                details.iter().any(|d| d.contains("preview enabled")))
                }) {
                    return;
                }
            }
            panic!("Timeline closed before card arrived");
        })
        .await,
        "decrypted agent card",
    );
    // New chat uses a private topic even when the operator already has a DM with the bot.
    let topic = alice.new_agent_room(&peer, "Tiny", "2026-12-11T00:00:00Z").await.expect("fresh topic");
    assert_ne!(topic, room.room_id().as_str());
    let topic_id = matrix_sdk::ruma::RoomId::parse(&topic).expect("topic ID");
    wait_for_room(alice, &topic_id).await;
    let opening = format!("First prompt {}",Uuid::new_v4());
    assert!(alice.first_agent_message(&topic,&peer,&opening,|| true).await.is_err(), "bot must join first");
    checked(bob.client.join_room_by_id(&topic_id).await,"join fresh topic");
    wait_for_room(bob,&topic_id).await;
    assert!(alice.first_agent_message(&topic,&peer,&opening,|| false).await.is_err());
    let event = alice.first_agent_message(&topic,&peer,&opening,|| true).await.expect("send opening");
    let replay = alice.first_agent_message(&topic,&peer,&opening,|| true).await.expect("retry opening");
    assert_eq!(event,replay);
    wait_for_message(bob,topic.clone(),&opening).await;
    let wire = json_response(checked(http.get(format!("{url}/_matrix/client/v3/rooms/{topic}/event/{event}"))
        .bearer_auth(bob.client.access_token().expect("test token")).send().await,"read opening on wire")).await;
    assert_eq!(wire["type"],"m.room.encrypted");
    assert!(!wire.to_string().contains(&opening));
    a_sync.abort();
    b_sync.abort();
    drop(accounts);
    std::fs::remove_dir_all(root).expect("clean up private fixture stores");
}
