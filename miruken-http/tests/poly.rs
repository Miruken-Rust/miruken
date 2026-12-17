//! H5: end-to-end tests of a client routing messages to a miruken http server.
//! Ports the `Route` cases of miruken-go `api/http/httpsrv/test/poly_test.go`.
//!
//! Each test starts its own server context on an ephemeral port, so ids start at 1.
//! Go's `Pipeline` case is `a_policy_adds_a_header` in `policies.rs`.

use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::Mutex;

use miruken::api::json::Any;
use miruken::api::{ConcurrentBatch, Message, Routed, ScheduledResult};
use miruken::validates::{self, Outcome, Validation};
use miruken::{handler, handles, maps, Composer, Deferred, Error, Instance};
use miruken_http::HttpOptions;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

// --- messages ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct PlayerData {
    id: i32,
    name: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct TeamData {
    id: i32,
    name: String,
    #[serde(default)]
    players: Vec<PlayerData>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct CreateTeam {
    name: String,
    #[serde(default)]
    players: Vec<PlayerData>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct TeamCreated {
    team: TeamData,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct GetTeamNotifications {}

/// Answered with a `[]any` of several types.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct GetMixed {}

fn feature() -> miruken_http::Feature {
    miruken_http::Feature::new()
        .register::<CreateTeam>("test.CreateTeam")
        .register::<TeamCreated>("test.TeamCreated")
        .register::<GetTeamNotifications>("test.GetTeamNotifications")
        .register::<GetMixed>("test.GetMixed")
        .register::<PlayerData>("test.PlayerData")
        .register::<TeamData>("test.TeamData")
}

fn create(name: &str) -> CreateTeam {
    CreateTeam {
        name: name.into(),
        ..CreateTeam::default()
    }
}

fn team(id: i32, name: &str) -> TeamData {
    TeamData {
        id,
        name: name.into(),
        players: Vec::new(),
    }
}

// --- server handlers --------------------------------------------------------------------

#[derive(Default)]
struct TeamApiHandler {
    next_id: AtomicI32,
}

#[handler(single)]
impl TeamApiHandler {
    #[validates]
    fn must_have_team_name(create: &CreateTeam, it: &Validation) {
        if create.name.is_empty() {
            it.add_error("Name", r#""Name" is required"#);
        }
    }

    #[handles]
    async fn create_team(
        &self,
        create: &CreateTeam,
        composer: Composer,
    ) -> Result<TeamData, Error> {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst) + 1;
        let team = TeamData {
            id,
            name: create.name.clone(),
            players: create.players.clone(),
        };
        composer
            .publish(&TeamCreated { team: team.clone() })
            .await?;
        Ok(team)
    }
}

#[derive(Default)]
struct TeamApiConsumer {
    notifications: Mutex<Vec<TeamCreated>>,
}

#[handler(single)]
impl TeamApiConsumer {
    #[handles]
    fn team_created(&self, created: &TeamCreated) {
        self.notifications.lock().unwrap().push(created.clone());
    }

    #[handles]
    fn team_notifications(&self, _: &GetTeamNotifications) -> Vec<TeamCreated> {
        self.notifications.lock().unwrap().clone()
    }
}

fn mixed() -> Vec<Any> {
    vec![
        Any::new(team(3, "Everton")),
        Any::new(PlayerData {
            id: 9,
            name: "Dixie Dean".into(),
        }),
        Any::new(5_i64),
        Any::new(()),
    ]
}

#[handles]
fn get_mixed(_: &GetMixed) -> Vec<Any> {
    mixed()
}

/// Answers a message that is itself a `[]any` with the elements, last one first.
#[handles]
#[allow(clippy::ptr_arg)] // the message's type is `Vec<Any>`
fn reverse(list: &Vec<Any>) -> Vec<Any> {
    list.iter().rev().cloned().collect()
}

// --- setup ------------------------------------------------------------------------------

/// Starts a server on `127.0.0.1:0` and returns its url.
async fn serve() -> String {
    let ctx = miruken::Setup::new()
        .install(feature())
        .handler::<TeamApiHandler>()
        .handler::<TeamApiConsumer>()
        .handler::<get_mixed>()
        .handler::<reverse>()
        .filter_spec(validates::filter())
        .build();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = miruken_http::router(ctx);
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{addr}")
}

fn client() -> miruken::Context {
    miruken::Setup::new().install(feature()).build()
}

/// The response, or why it failed: outside a batch a failure is returned by
/// `send_routed` itself, inside one by the `Deferred`.
async fn route(ctx: &miruken::Context, routed: &Routed) -> Result<Instance, Error> {
    ctx.send_routed(routed).await?.await
}

async fn notifications(ctx: &miruken::Context, url: &str) -> Vec<TeamCreated> {
    let events = route(ctx, &Routed::new(GetTeamNotifications {}, url))
        .await
        .unwrap();
    let events = events.get::<Vec<TeamCreated>>().unwrap();
    (*events).clone()
}

fn concurrent(requests: impl IntoIterator<Item = CreateTeam>, url: &str) -> Routed {
    Routed::new(
        ConcurrentBatch {
            requests: requests.into_iter().map(Message::new).collect(),
        },
        url,
    )
}

fn assert_name_required(outcome: &Outcome) {
    assert!(!outcome.is_valid());
    assert_eq!(outcome.to_string(), r#"Name: "Name" is required"#);
    assert_eq!(outcome.fields(), ["Name"]);
    assert_eq!(outcome.field_errors("Name"), [r#""Name" is required"#]);
}

fn outcome_of(err: &Error) -> &Outcome {
    match err {
        Error::Validation(outcome) => outcome,
        other => panic!("expected a validation error, got {other:?}"),
    }
}

fn assert_mixed<'a>(items: impl IntoIterator<Item = &'a Any>) {
    let items: Vec<&Any> = items.into_iter().collect();
    assert_eq!(items.len(), 4);
    assert_eq!(*items[0].get::<TeamData>().unwrap(), team(3, "Everton"));
    assert_eq!(items[1].get::<PlayerData>().unwrap().name, "Dixie Dean");
    assert_eq!(*items[2].get::<Value>().unwrap(), json!(5));
    assert!(items[3].is::<()>());
}

// --- tests ------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn send() {
    let url = serve().await;
    let client = client();
    let response = route(&client, &Routed::new(create("Tottenham"), &url))
        .await
        .unwrap();
    assert_eq!(*response.get::<TeamData>().unwrap(), team(1, "Tottenham"));

    let events = notifications(&client, &url).await;
    assert!(events.contains(&TeamCreated {
        team: team(1, "Tottenham")
    }));
}

#[tokio::test(flavor = "multi_thread")]
async fn publish() {
    let url = serve().await;
    let client = client();
    let created = TeamCreated {
        team: team(8, "Liverpool"),
    };
    client
        .publish(&Routed::new(created.clone(), &url))
        .await
        .unwrap();

    let events = notifications(&client, &url).await;
    assert!(events.contains(&created));
}

#[tokio::test(flavor = "multi_thread")]
async fn concurrent_single() {
    let url = serve().await;
    let response = route(&client(), &concurrent([create("Tottenham")], &url))
        .await
        .unwrap();
    let result = response.get::<ScheduledResult>().unwrap();
    assert_eq!(result.responses.len(), 1);
    let created = result.responses[0].as_ref().unwrap();
    let created = created.get::<TeamData>().unwrap();
    assert!(created.id > 0);
    assert_eq!(created.name, "Tottenham");
}

#[tokio::test(flavor = "multi_thread")]
async fn concurrent_batch_single() {
    let url = serve().await;
    let pending: Deferred<Instance> = client()
        .batch(|batch| async move {
            batch
                .send_routed(&Routed::new(create("Chelsea"), url))
                .await
                .unwrap()
        })
        .await
        .unwrap();
    let response = pending.await.unwrap();
    let created = response.get::<TeamData>().unwrap();
    assert!(created.id > 0);
    assert_eq!(created.name, "Chelsea");
}

#[tokio::test(flavor = "multi_thread")]
async fn concurrent_single_error() {
    let url = serve().await;
    let response = route(&client(), &concurrent([create("")], &url))
        .await
        .unwrap();
    let result = response.get::<ScheduledResult>().unwrap();
    assert_eq!(result.responses.len(), 1);
    let err = result.responses[0].as_ref().unwrap_err();
    assert_name_required(outcome_of(err));
}

#[tokio::test(flavor = "multi_thread")]
async fn concurrent_batch_single_error() {
    let url = serve().await;
    let pending: Deferred<Instance> = client()
        .batch(|batch| async move {
            batch
                .send_routed(&Routed::new(create(""), url))
                .await
                .unwrap()
        })
        .await
        .unwrap();
    let err = pending.await.unwrap_err();
    assert_name_required(outcome_of(&err));
}

#[tokio::test(flavor = "multi_thread")]
async fn concurrent_mixed() {
    let url = serve().await;
    let response = route(
        &client(),
        &concurrent([create("Liverpool"), create("")], &url),
    )
    .await
    .unwrap();
    let result = response.get::<ScheduledResult>().unwrap();
    assert_eq!(result.responses.len(), 2);
    let created = result.responses[0].as_ref().unwrap();
    let created = created.get::<TeamData>().unwrap();
    assert!(created.id > 0);
    assert_eq!(created.name, "Liverpool");
    let err = result.responses[1].as_ref().unwrap_err();
    assert_name_required(outcome_of(err));
}

#[tokio::test(flavor = "multi_thread")]
async fn validation_error() {
    let url = serve().await;
    let err = route(&client(), &Routed::new(CreateTeam::default(), url))
        .await
        .unwrap_err();
    assert_name_required(outcome_of(&err));
}

/// Go's `BadFormatter`: writes a format the server can't read.
#[maps(to = "application/bad")]
fn bad_formatter(_: &Message) -> Vec<u8> {
    br#"{"Name":"Tottenham"}"#.to_vec()
}

#[tokio::test(flavor = "multi_thread")]
async fn unknown_format() {
    let url = serve().await;
    let client = miruken::Setup::new()
        .install(feature())
        .handler::<bad_formatter>()
        .build();
    let error = client
        .with_options(HttpOptions::new().format("application/bad"))
        .send_routed(&Routed::new(create("Tottenham"), url.as_str()))
        .await
        .unwrap_err();
    assert!(matches!(error, Error::NotHandled { .. }), "{error}");
}

/// Go's `[]any`: the elements of an answer have their own types.
#[tokio::test(flavor = "multi_thread")]
async fn any_list_answer() {
    let url = serve().await;
    let response = route(&client(), &Routed::new(GetMixed {}, url))
        .await
        .unwrap();
    assert_mixed(response.get::<Vec<Any>>().unwrap().iter());
}

#[tokio::test(flavor = "multi_thread")]
async fn any_list_answer_in_a_batch() {
    let url = serve().await;
    let batch = ConcurrentBatch {
        requests: vec![Message::new(GetMixed {}), Message::new(mixed())],
    };
    let response = route(&client(), &Routed::new(batch, url)).await.unwrap();
    let result = response.get::<ScheduledResult>().unwrap();
    assert_eq!(result.responses.len(), 2);
    let answer = result.responses[0].as_ref().unwrap();
    assert_mixed(answer.get::<Vec<Any>>().unwrap().iter());
    let reversed = result.responses[1].as_ref().unwrap();
    assert_mixed(reversed.get::<Vec<Any>>().unwrap().iter().rev());
}

#[tokio::test(flavor = "multi_thread")]
async fn any_list_message() {
    let url = serve().await;
    let response = route(&client(), &Routed::new(mixed(), url)).await.unwrap();
    assert_mixed(response.get::<Vec<Any>>().unwrap().iter().rev());
}
