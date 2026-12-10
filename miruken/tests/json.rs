//! JSON. Ports miruken-go `api/json/stdjson/test/mapper_test.go`, plus the api
//! surrogates from `api/json` and `api/json/stdjson`.

#![cfg(feature = "json")]

use std::io::Cursor;

use miruken::api::json::{self, Json, JsonError, TypeFieldInfo};
use miruken::api::{self, Message};
use miruken::validates::Outcome;
use miruken::{block_on, handler, Error, Instance, Setup};
use serde::{Deserialize, Serialize};
use serde_json::{json as js, Value};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "PascalCase")]
struct PlayerData {
    id: i32,
    name: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "PascalCase")]
struct TeamData {
    id: i32,
    name: String,
    #[serde(default)]
    players: Vec<PlayerData>,
}

#[derive(Serialize, Deserialize, Debug, PartialEq)]
#[serde(rename_all = "PascalCase")]
struct Person {
    name: String,
    age: i32,
}

fn player(id: i32, name: &str) -> PlayerData {
    PlayerData {
        id,
        name: name.into(),
    }
}

fn breakaway(id: i32) -> TeamData {
    TeamData {
        id,
        name: "Breakaway".into(),
        players: vec![
            player(1, "Sean Rose"),
            player(4, "Mark Kingston"),
            player(8, "Michael Binder"),
        ],
    }
}

/// Go's `PlayerMapper`: overrides json for `PlayerData`.
#[derive(Default)]
struct PlayerMapper;

#[handler]
impl PlayerMapper {
    #[maps(key = "application/json")]
    fn to_player_json(data: &PlayerData) -> Vec<u8> {
        format!(
            r#"{{"id":{},"name":"{}"}}"#,
            data.id,
            data.name.to_uppercase()
        )
        .into_bytes()
    }
}

/// Go's `TypeIdMapper`: .NET-style type ids.
#[derive(Default)]
struct TypeIdMapper;

#[handler]
impl TypeIdMapper {
    #[maps(key = "type:info:dotnet")]
    fn player_dotnet(_: &PlayerData) -> TypeFieldInfo {
        TypeFieldInfo {
            type_field: "$type".into(),
            type_value: "Player,TeamApi".into(),
            values_field: "$values".into(),
        }
    }

    #[maps(key = "type:info:dotnet")]
    fn team_dotnet(_: &TeamData) -> TypeFieldInfo {
        TypeFieldInfo {
            type_field: "$type".into(),
            type_value: "Team,TeamApi".into(),
            values_field: "$values".into(),
        }
    }
}

fn ctx() -> miruken::Context {
    Setup::new()
        .install(json::Feature::new().register::<TeamData>("test.TeamData"))
        .handler::<PlayerMapper>()
        .handler::<TypeIdMapper>()
        .build()
}

fn s(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes).unwrap()
}

const BREAKAWAY: &str = r#""Id":9,"Name":"Breakaway","Players":[{"Id":1,"Name":"Sean Rose"},{"Id":4,"Name":"Mark Kingston"},{"Id":8,"Name":"Michael Binder"}]"#;

// ============================================================== to json

#[test]
fn type_id() {
    let ctx = ctx();
    let info: TypeFieldInfo = block_on(ctx.map_to(&player(0, ""), "type:info:dotnet")).unwrap();
    assert_eq!(info.type_field, "$type");
    assert_eq!(info.type_value, "Player,TeamApi");
}

#[test]
fn to_json_struct_primitive_array_map() {
    block_on(async {
        let ctx = ctx();
        let person = Person {
            name: "John Smith".into(),
            age: 23,
        };
        assert_eq!(
            json::to_string(&ctx, &person).await.unwrap(),
            r#"{"Name":"John Smith","Age":23}"#
        );
        assert_eq!(json::to_string(&ctx, &12).await.unwrap(), "12");
        assert_eq!(json::to_string(&ctx, &"hello").await.unwrap(), r#""hello""#);
        assert_eq!(
            json::to_string(&ctx, &vec![1, 2, 3]).await.unwrap(),
            "[1,2,3]"
        );
        assert_eq!(
            json::to_string(&ctx, &vec!["A", "B", "C"]).await.unwrap(),
            r#"["A","B","C"]"#
        );
        assert_eq!(
            json::to_string(&ctx, &vec![Value::Null]).await.unwrap(),
            "[null]"
        );
        let map = js!({"Id": 2, "Name": "George Best"});
        assert_eq!(
            json::to_string(&ctx, &map).await.unwrap(),
            r#"{"Id":2,"Name":"George Best"}"#
        );
    })
}

#[test]
fn to_json_with_indent() {
    let ctx = ctx();
    let person = Person {
        name: "Sarah Conner".into(),
        age: 38,
    };
    let out = block_on(Json::new(&ctx).indent("  ").to_string(&person)).unwrap();
    assert_eq!(out, "{\n  \"Name\": \"Sarah Conner\",\n  \"Age\": 38\n}");
}

#[test]
fn to_json_camel_case() {
    let ctx = ctx();
    let out = block_on(Json::new(&ctx).camel_case().to_string(&breakaway(9))).unwrap();
    assert_eq!(
        out,
        r#"{"id":9,"name":"Breakaway","players":[{"id":1,"name":"Sean Rose"},{"id":4,"name":"Mark Kingston"},{"id":8,"name":"Michael Binder"}]}"#
    );
}

#[test]
fn to_json_typed() {
    block_on(async {
        let ctx = ctx();
        let poly = Json::new(&ctx).polymorphic();
        assert_eq!(
            poly.to_string(&breakaway(9)).await.unwrap(),
            format!(r#"{{"@type":"test.TeamData",{BREAKAWAY}}}"#)
        );
        assert_eq!(poly.to_string(&22i64).await.unwrap(), "22");
        assert_eq!(
            poly.to_string(&"World".to_string()).await.unwrap(),
            r#""World""#
        );
    })
}

#[test]
fn to_json_typed_array() {
    block_on(async {
        let ctx = ctx();
        let poly = Json::new(&ctx).polymorphic();
        assert_eq!(
            poly.to_string(&vec![2i64, 4, 6]).await.unwrap(),
            r#"{"@type":"[]int","@values":[2,4,6]}"#
        );
        assert_eq!(
            poly.to_string(&vec!["X".to_string(), "Y".into(), "Z".into()])
                .await
                .unwrap(),
            r#"{"@type":"[]string","@values":["X","Y","Z"]}"#
        );
        assert_eq!(
            poly.to_string(&vec![Value::Null]).await.unwrap(),
            r#"{"@type":"[]interface {}","@values":[null]}"#
        );
        assert_eq!(
            poly.to_string(&vec![breakaway(9)]).await.unwrap(),
            format!(r#"{{"@type":"[]test.TeamData","@values":[{{{BREAKAWAY}}}]}}"#)
        );
    })
}

#[test]
fn to_json_typed_indent() {
    let ctx = ctx();
    let out = block_on(
        Json::new(&ctx)
            .polymorphic()
            .prefix("abc")
            .indent("def")
            .to_string(&breakaway(9)),
    )
    .unwrap();
    assert_eq!(out, "{\nabcdef\"@type\": \"test.TeamData\",\nabcdef\"Id\": 9,\nabcdef\"Name\": \"Breakaway\",\nabcdef\"Players\": [\nabcdefdef{\nabcdefdefdef\"Id\": 1,\nabcdefdefdef\"Name\": \"Sean Rose\"\nabcdefdef},\nabcdefdef{\nabcdefdefdef\"Id\": 4,\nabcdefdefdef\"Name\": \"Mark Kingston\"\nabcdefdef},\nabcdefdef{\nabcdefdefdef\"Id\": 8,\nabcdefdefdef\"Name\": \"Michael Binder\"\nabcdefdef}\nabcdef]\nabc}");
}

#[test]
fn to_json_typed_override_type_id() {
    let ctx = ctx();
    let out = block_on(
        Json::new(&ctx)
            .polymorphic()
            .type_info_format("type:info:dotnet")
            .to_string(&breakaway(9)),
    )
    .unwrap();
    assert_eq!(out, format!(r#"{{"$type":"Team,TeamApi",{BREAKAWAY}}}"#));
}

#[test]
fn to_json_typed_camel_case() {
    let ctx = ctx();
    let team = TeamData {
        id: 14,
        name: "Liverpool".into(),
        players: vec![],
    };
    let out = block_on(Json::new(&ctx).polymorphic().camel_case().to_string(&team)).unwrap();
    // Go writes a nil slice as null; an empty Vec is [].
    assert_eq!(
        out,
        r#"{"@type":"test.TeamData","id":14,"name":"Liverpool","players":[]}"#
    );
}

#[test]
fn to_json_override() {
    let ctx = ctx();
    let out = block_on(json::to_string(&ctx, &player(1, "Tim Howard"))).unwrap();
    assert_eq!(out, r#"{"id":1,"name":"TIM HOWARD"}"#);
}

#[test]
fn to_json_writer() {
    block_on(async {
        let ctx = ctx();
        let person = Person {
            name: "James Webb".into(),
            age: 85,
        };
        let mut out = Vec::new();
        Json::new(&ctx).to_writer(&person, &mut out).await.unwrap();
        assert_eq!(s(out), "{\"Name\":\"James Webb\",\"Age\":85}\n");

        let mut out = Vec::new();
        Json::new(&ctx)
            .indent("  ")
            .to_writer(&person, &mut out)
            .await
            .unwrap();
        assert_eq!(s(out), "{\n  \"Name\": \"James Webb\",\n  \"Age\": 85\n}\n");

        let mut out = Vec::new();
        Json::new(&ctx)
            .polymorphic()
            .to_writer(&breakaway(15), &mut out)
            .await
            .unwrap();
        assert_eq!(
            s(out),
            format!(
                "{{\"@type\":\"test.TeamData\",{}}}\n",
                BREAKAWAY.replace("\"Id\":9", "\"Id\":15")
            )
        );
    })
}

// ============================================================== from json

#[test]
fn from_json_plain() {
    block_on(async {
        let ctx = ctx();
        let person: Person = json::from_slice(&ctx, br#"{"Name":"Ralph Hall","Age":84}"#)
            .await
            .unwrap();
        assert_eq!(
            person,
            Person {
                name: "Ralph Hall".into(),
                age: 84
            }
        );
        assert_eq!(json::from_slice::<i32>(&ctx, b"9").await.unwrap(), 9);
        assert_eq!(
            json::from_slice::<String>(&ctx, br#""hello""#)
                .await
                .unwrap(),
            "hello"
        );
        assert_eq!(
            json::from_slice::<Vec<i32>>(&ctx, b"[3,6,9]")
                .await
                .unwrap(),
            [3, 6, 9]
        );
        assert_eq!(
            json::from_slice::<Vec<String>>(&ctx, br#"["E","F","G"]"#)
                .await
                .unwrap(),
            ["E", "F", "G"]
        );
        let map: Value = json::from_slice(&ctx, br#"{"Name":"Ralph Hall","Age":84}"#)
            .await
            .unwrap();
        assert_eq!(map["Age"], 84);
        let reader = Cursor::new(r#"{"Name":"Ralph Hall","Age":84}"#);
        let person: Person = Json::new(&ctx).decode_reader(reader).await.unwrap();
        assert_eq!(person.age, 84);
    })
}

#[test]
fn from_json_typed() {
    block_on(async {
        let ctx = ctx();
        let poly = Json::new(&ctx).polymorphic();
        let team: TeamData = poly
            .decode_slice(br#"{"@type":"test.TeamData","Id":9,"Name":"Liverpool"}"#)
            .await
            .unwrap();
        assert_eq!(
            team,
            TeamData {
                id: 9,
                name: "Liverpool".into(),
                players: vec![]
            }
        );
        assert_eq!(poly.decode_slice::<i64>(b"99").await.unwrap(), 99);
        assert_eq!(
            poly.decode_slice::<String>(br#""world""#).await.unwrap(),
            "world"
        );
        let reader = Cursor::new(r#"{"@type":"test.TeamData","Id":9,"Name":"Manchester United"}"#);
        let team: TeamData = poly.decode_reader(reader).await.unwrap();
        assert_eq!(team.name, "Manchester United");
    })
}

#[test]
fn from_json_typed_array() {
    block_on(async {
        let ctx = ctx();
        let poly = Json::new(&ctx).polymorphic();
        assert_eq!(
            poly.decode_slice::<Vec<i64>>(b"[100,200,300]")
                .await
                .unwrap(),
            [100, 200, 300]
        );
        assert_eq!(
            poly.decode_slice::<Vec<i8>>(br#"{"@type":"[]int8","@values":[2,4,6]}"#)
                .await
                .unwrap(),
            [2, 4, 6]
        );
        assert_eq!(
            poly.decode_slice::<Vec<String>>(
                br#"{"@type":"[]string","@values":["Craig","Brenda","Lauren"]}"#
            )
            .await
            .unwrap(),
            ["Craig", "Brenda", "Lauren"]
        );
        let teams: Vec<TeamData> = poly
            .decode_slice(
                format!(r#"{{"@type":"[]test.TeamData","@values":[{{{BREAKAWAY}}}]}}"#).as_bytes(),
            )
            .await
            .unwrap();
        assert_eq!(teams, [breakaway(9)]);
        let teams: Vec<TeamData> = poly
            .decode_slice(format!(r#"[{{"@type":"test.TeamData",{BREAKAWAY}}}]"#).as_bytes())
            .await
            .unwrap();
        assert_eq!(teams, [breakaway(9)]);
    })
}

#[test]
fn from_json_late() {
    block_on(async {
        let ctx = ctx();
        let poly = Json::new(&ctx).polymorphic();
        let late = poly
            .decode_reader_any(Cursor::new(
                r#"{"@type":"test.TeamData","Id":11,"Name":"Chelsea"}"#,
            ))
            .await
            .unwrap();
        assert_eq!(
            *late.get::<TeamData>().unwrap(),
            TeamData {
                id: 11,
                name: "Chelsea".into(),
                players: vec![]
            }
        );

        let untyped = poly
            .decode_slice_any(br#"{"Id":23,"Name":"Everton"}"#)
            .await
            .unwrap();
        assert_eq!(
            *untyped.get::<Value>().unwrap(),
            js!({"Id": 23, "Name": "Everton"})
        );
    })
}

#[test]
fn from_json_without_type_info() {
    let ctx = ctx();
    let team: TeamData = block_on(
        Json::new(&ctx)
            .polymorphic()
            .decode_slice(br#"{"Id":23,"Name":"Everton"}"#),
    )
    .unwrap();
    assert_eq!(team.name, "Everton");
}

#[test]
fn from_json_unknown_type_id() {
    let ctx = ctx();
    let err = block_on(
        Json::new(&ctx)
            .polymorphic()
            .decode_slice::<TeamData>(br#"{"@type":"test.Team","Id":9,"Name":"Leeds United"}"#),
    )
    .unwrap_err();
    assert!(
        err.to_string().contains(r#"unknown type id "test.Team""#),
        "{err}"
    );
}

// ============================================================== api surrogates

#[test]
fn message_envelope_round_trip() {
    block_on(async {
        let ctx = ctx();
        let j = Json::new(&ctx);
        let bytes = j.encode_message(&Message::new(breakaway(9))).await.unwrap();
        assert_eq!(
            s(bytes.clone()),
            format!(r#"{{"payload":{{"@type":"test.TeamData",{BREAKAWAY}}}}}"#)
        );
        let message = j.decode_message(&bytes).await.unwrap();
        assert_eq!(message.get::<TeamData>(), Some(&breakaway(9)));
    })
}

#[test]
fn batches_round_trip() {
    block_on(async {
        let ctx = ctx();
        let j = Json::new(&ctx);
        let batch = api::ConcurrentBatch {
            requests: vec![Message::new(breakaway(1)), Message::new("hi".to_string())],
        };
        let bytes = j.encode_message(&Message::new(batch)).await.unwrap();
        let text = s(bytes.clone());
        assert!(
            text.starts_with(
                r#"{"payload":{"@type":"json.Concurrent","@values":[{"@type":"test.TeamData""#
            ),
            "{text}"
        );
        assert!(
            text.ends_with(r#""hi"]}}"#),
            "strings need no type info: {text}"
        );

        let decoded = j.decode_message(&bytes).await.unwrap();
        let batch = decoded.get::<api::ConcurrentBatch>().unwrap();
        assert_eq!(batch.requests[0].get::<TeamData>(), Some(&breakaway(1)));
        // Untyped json values come back as serde_json::Value.
        assert_eq!(batch.requests[1].get::<Value>(), Some(&js!("hi")));
    })
}

#[test]
fn scheduled_result_round_trip() {
    block_on(async {
        let ctx = ctx();
        let j = Json::new(&ctx);
        let mut outcome = Outcome::default();
        outcome.add_error("Name", r#""Name" is required"#);
        outcome.add_error("Coach.License", "licensed Coach is required");
        let result = api::ScheduledResult {
            responses: vec![
                Ok(Instance::new(breakaway(3))),
                Err(Error::Invalid("stock exchange is down".into())),
                Err(Error::Validation(Box::new(outcome.clone()))),
                Ok(Instance::new(())),
            ],
        };
        let bytes = j.to_vec_any(&Instance::new(result)).await.unwrap();
        let text = s(bytes.clone());
        assert!(text.starts_with(r#"{"@type":"stdjson.ScheduledResult","@values":[{"left":false,"value":{"@type":"test.TeamData""#), "{text}");
        assert!(
            text.contains(
                r#"{"left":true,"value":{"@type":"json.Error","Message":"stock exchange is down"}}"#
            ),
            "{text}"
        );
        assert!(text.contains(r#"{"PropertyName":"Coach","Errors":null,"Nested":[{"PropertyName":"License","Errors":["licensed Coach is required"],"Nested":null}]}"#), "{text}");
        assert!(text.ends_with(r#"{"left":false,"value":null}]}"#), "{text}");

        let decoded = j.decode_slice_any(&bytes).await.unwrap();
        let result = decoded.get::<api::ScheduledResult>().unwrap();
        assert_eq!(
            *result.responses[0]
                .as_ref()
                .unwrap()
                .get::<TeamData>()
                .unwrap(),
            breakaway(3)
        );
        assert_eq!(
            result.responses[1].as_ref().unwrap_err().to_string(),
            "stock exchange is down"
        );
        match result.responses[2].as_ref().unwrap_err() {
            Error::Validation(decoded) => assert_eq!(**decoded, outcome),
            other => panic!("expected a validation error, got {other:?}"),
        }
        assert!(result.responses[3].as_ref().unwrap().is::<()>());
    })
}

#[test]
fn unregistered_types_cannot_be_sent_untyped() {
    let ctx = ctx();
    let err = block_on(Json::new(&ctx).encode_message(&Message::new(Person {
        name: "x".into(),
        age: 1,
    })))
    .unwrap_err();
    assert!(err.to_string().contains("is not registered"), "{err}");
}

#[test]
fn from_json_untyped_array() {
    block_on(async {
        let ctx = ctx();
        let json = Json::new(&ctx);
        let items = json
            .decode_slice_many_any(
                br#"[{"@type":"test.TeamData","Id":11,"Name":"Chelsea"},"text",5]"#,
            )
            .await
            .unwrap();
        assert_eq!(items.len(), 3);
        assert_eq!(items[0].get::<TeamData>().unwrap().name, "Chelsea");
        assert_eq!(*items[1].get::<Value>().unwrap(), js!("text"));
        assert_eq!(*items[2].get::<Value>().unwrap(), js!(5));

        // Go's wrapped form for []any, and one whose element type is registered.
        let wrapped = json
            .decode_reader_many_any(Cursor::new(
                r#"{"@type":"[]interface {}","@values":[{"$type":"test.TeamData","Id":1,"Name":"A"},true]}"#,
            ))
            .await
            .unwrap();
        assert_eq!(wrapped[0].get::<TeamData>().unwrap().id, 1);
        assert_eq!(*wrapped[1].get::<Value>().unwrap(), js!(true));
        let teams = json
            .decode_slice_many_any(
                br#"{"@type":"[]test.TeamData","@values":[{"Id":2,"Name":"B"}]}"#,
            )
            .await
            .unwrap();
        assert_eq!(teams[0].get::<TeamData>().unwrap().name, "B");

        // Not an array.
        let err = json
            .decode_slice_many_any(br#"{"Id":23}"#)
            .await
            .unwrap_err();
        assert!(matches!(err, Error::Json(JsonError::Malformed(_))), "{err}");
        let err = json
            .decode_slice_many_any(br#"{"@type":"[]nope","@values":[]}"#)
            .await
            .unwrap_err();
        assert!(
            matches!(err, Error::Json(JsonError::UnknownTypeId(_))),
            "{err}"
        );
    })
}
