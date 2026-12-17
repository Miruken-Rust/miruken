//! JSON. Ports miruken-go `api/json/stdjson/test/mapper_test.go`, plus the api
//! surrogates from `api/json` and `api/json/stdjson`.
//!
//! Go's `feature_test.go` has no cases: it is the generated list of handlers, which `ctx`
//! registers here. Go decodes into pointers or values (`*TeamData`, `TeamData`); both are
//! a `TeamData` here. Its `io.Reader` and `*bytes.Buffer` sources are any `impl Read`.

#![cfg(feature = "json")]

use std::collections::HashMap;
use std::io::Cursor;
use std::sync::Arc;

use miruken::api::json::{self, AsAny, Json, JsonError, Poly, TypeFieldInfo};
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
    #[maps(to = "application/json")]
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
    #[maps(to = "type:info:dotnet")]
    fn player_dotnet(_: &PlayerData) -> TypeFieldInfo {
        TypeFieldInfo {
            type_field: "$type".into(),
            type_value: "Player,TeamApi".into(),
            values_field: "$values".into(),
        }
    }

    #[maps(to = "type:info:dotnet")]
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
        // Go's `[]any{TeamData{..}}`: the elements carry their own type info.
        let any = vec![json::Any::new(breakaway(9)), json::Any::new(())];
        let text = poly.to_string(&any).await.unwrap();
        assert_eq!(
            text,
            format!(
                r#"{{"@type":"[]interface {{}}","@values":[{{"@type":"test.TeamData",{BREAKAWAY}}},null]}}"#
            )
        );
        let back = poly.decode_slice_many_any(text.as_bytes()).await.unwrap();
        assert_eq!(*back[0].get::<TeamData>().unwrap(), breakaway(9));
        assert!(back[1].is::<()>());
        // The same array inside an untyped value: the elements are typed there too.
        let nested = poly.to_vec_any(&Instance::new(any)).await.unwrap();
        assert_eq!(s(nested), text);
        let late = poly.decode_slice_any(text.as_bytes()).await.unwrap();
        let late = late.get::<Vec<json::Any>>().unwrap();
        assert_eq!(*late[0].get::<TeamData>().unwrap(), breakaway(9));
        assert!(late[1].is::<()>());
        // A plain array names no type, so it stays json.
        let plain = poly.decode_slice_any(br#"[1,null]"#).await.unwrap();
        assert_eq!(*plain.get::<Value>().unwrap(), js!([1, null]));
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

/// What Go writes for the same map, with `EscapeHTML` on.
const ESCAPED: &str = r#"{"a\u0026b":"\u003cb\u003ex\u003c/b\u003e\u2028\u2029 \"q\" é\n"}"#;

fn html() -> HashMap<String, String> {
    HashMap::from([(
        "a&b".to_string(),
        "<b>x</b>\u{2028}\u{2029} \"q\" é\n".to_string(),
    )])
}

#[test]
fn to_json_escape_html() {
    block_on(async {
        let ctx = ctx();
        let j = Json::new(&ctx);
        let plain = j.to_string(&html()).await.unwrap();
        assert_eq!(
            plain,
            "{\"a&b\":\"<b>x</b>\u{2028}\u{2029} \\\"q\\\" é\\n\"}"
        );
        let off = j.clone().escape_html(false).to_string(&html()).await;
        assert_eq!(off.unwrap(), plain);

        let escaped = j.clone().escape_html(true).to_string(&html()).await;
        assert_eq!(escaped.unwrap(), ESCAPED);
        for text in [plain.as_str(), ESCAPED] {
            let back: HashMap<String, String> = j.decode_slice(text.as_bytes()).await.unwrap();
            assert_eq!(back, html());
        }
    })
}

#[test]
fn to_json_escape_html_with_indent_prefix_and_camel_case() {
    block_on(async {
        let ctx = ctx();
        let j = Json::new(&ctx).escape_html(true);
        assert_eq!(
            j.clone().indent("  ").to_string(&html()).await.unwrap(),
            ESCAPED
                .replace('{', "{\n  ")
                .replace("\":", "\": ")
                .replace('}', "\n}")
        );

        let team = TeamData {
            id: 1,
            name: "R&D".into(),
            players: vec![player(2, "<Tim>"), player(3, "Al")],
        };
        let j = j.camel_case();
        assert_eq!(
            j.to_string(&team).await.unwrap(),
            r#"{"id":1,"name":"R\u0026D","players":[{"id":2,"name":"\u003cTim\u003e"},{"id":3,"name":"Al"}]}"#
        );
        // The layout is the one without escaping; the prefix isn't json, so it is kept.
        let pretty = j.clone().indent(" ").prefix(">");
        let unescaped = pretty.clone().escape_html(false).to_string(&team).await;
        assert_eq!(
            pretty.to_string(&team).await.unwrap(),
            unescaped
                .unwrap()
                .replace("R&D", r"R\u0026D")
                .replace("<Tim>", r"\u003cTim\u003e")
        );
    })
}

#[test]
fn escape_html_applies_to_messages() {
    block_on(async {
        let ctx = ctx();
        let j = Json::new(&ctx).escape_html(true);
        let team = TeamData {
            name: "R&D".into(),
            ..Default::default()
        };
        let bytes = j.encode_message(&Message::new(team.clone())).await.unwrap();
        assert_eq!(
            s(bytes.clone()),
            r#"{"payload":{"@type":"test.TeamData","Id":0,"Name":"R\u0026D","Players":[]}}"#
        );
        let message = j.decode_message(&bytes).await.unwrap();
        assert_eq!(message.get::<TeamData>(), Some(&team));
    })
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

        let mut out = Vec::new();
        Json::new(&ctx)
            .camel_case()
            .to_writer(&breakaway(15), &mut out)
            .await
            .unwrap();
        assert_eq!(
            s(out),
            "{\"id\":15,\"name\":\"Breakaway\",\"players\":[{\"id\":1,\"name\":\"Sean Rose\"},{\"id\":4,\"name\":\"Mark Kingston\"},{\"id\":8,\"name\":\"Michael Binder\"}]}\n"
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
        let map: HashMap<String, Value> =
            json::from_slice(&ctx, br#"{"Name":"Ralph Hall","Age":84}"#)
                .await
                .unwrap();
        assert_eq!(map["Age"], 84);
        assert_eq!(map["Name"], "Ralph Hall");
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
    // Go decodes an `any` without type info as a map.
    let any: Value = block_on(
        Json::new(&ctx)
            .polymorphic()
            .decode_slice(br#"{"Id":19,"Name":"Wolves"}"#),
    )
    .unwrap();
    assert_eq!(any, js!({"Id": 19, "Name": "Wolves"}));
    let team: TeamData = block_on(
        Json::new(&ctx)
            .polymorphic()
            .decode_slice(br#"{"Id":23,"Name":"Everton"}"#),
    )
    .unwrap();
    assert_eq!(team.name, "Everton");
}

/// What a Go service fills: nil slices and maps are `null`.
#[derive(Deserialize, Debug, PartialEq)]
#[serde(rename_all = "PascalCase")]
struct FromGo {
    #[serde(default, deserialize_with = "json::null_default")]
    players: Vec<PlayerData>,
    #[serde(default, deserialize_with = "json::null_default")]
    tags: HashMap<String, String>,
    #[serde(default, deserialize_with = "json::null_default")]
    name: String,
}

#[test]
fn null_default_reads_null_missing_and_values() {
    let ctx = ctx();
    let decode = |text: &str| block_on(json::from_slice::<FromGo>(&ctx, text.as_bytes()));
    let empty = FromGo {
        players: vec![],
        tags: HashMap::new(),
        name: String::new(),
    };
    assert_eq!(
        decode(r#"{"Players":null,"Tags":null,"Name":null}"#).unwrap(),
        empty
    );
    assert_eq!(decode("{}").unwrap(), empty);
    assert_eq!(
        decode(r#"{"Players":[{"Id":1,"Name":"Tim"}],"Tags":{"a":"b"},"Name":"Go"}"#).unwrap(),
        FromGo {
            players: vec![player(1, "Tim")],
            tags: HashMap::from([("a".into(), "b".into())]),
            name: "Go".into(),
        }
    );
    // Only `null` is replaced: a value of the wrong type is still an error.
    decode(r#"{"Players":"none"}"#).unwrap_err();
    // Without the helper, `default` covers a missing field only.
    block_on(json::from_slice::<TeamData>(
        &ctx,
        br#"{"Id":1,"Name":"Go","Players":null}"#,
    ))
    .unwrap_err();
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
fn a_message_without_a_value_is_a_null_payload() {
    block_on(async {
        let ctx = ctx();
        let j = Json::new(&ctx);
        let bytes = j.encode_message(&Message::new(())).await.unwrap();
        assert_eq!(s(bytes.clone()), r#"{"payload":null}"#);
        let message = j.decode_message(&bytes).await.unwrap();
        assert!(message.instance().is::<()>());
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

/// Go's `[]any` as a message: each element has the type it names.
#[test]
fn any_list_message_round_trip() {
    block_on(async {
        let ctx = Setup::new()
            .install(
                json::Feature::new()
                    .register::<TeamData>("test.TeamData")
                    .register::<PlayerData>("test.PlayerData"),
            )
            .build();
        let j = Json::new(&ctx);
        let list = vec![
            json::Any::new(chelsea()),
            json::Any::new(player(4, "Mark Kingston")),
            json::Any::new(5_i64),
            json::Any::new(()),
            json::Any::new(vec![json::Any::new(chelsea())]),
        ];
        let bytes = j.encode_message(&Message::new(list)).await.unwrap();
        assert_eq!(
            s(bytes.clone()),
            format!(
                r#"{{"payload":{{"@type":"[]interface {{}}","@values":[{{"@type":"test.TeamData",{CHELSEA}}},{{"@type":"test.PlayerData","Id":4,"Name":"Mark Kingston"}},5,null,{{"@type":"[]interface {{}}","@values":[{{"@type":"test.TeamData",{CHELSEA}}}]}}]}}}}"#
            )
        );

        let message = j.decode_message(&bytes).await.unwrap();
        let list = message.get::<Vec<json::Any>>().unwrap();
        assert_eq!(list.len(), 5);
        assert_eq!(*list[0].get::<TeamData>().unwrap(), chelsea());
        assert_eq!(
            *list[1].get::<PlayerData>().unwrap(),
            player(4, "Mark Kingston")
        );
        assert_eq!(*list[2].get::<Value>().unwrap(), js!(5));
        assert!(list[3].is::<()>());
        let nested = list[4].get::<Vec<json::Any>>().unwrap();
        assert_eq!(*nested[0].get::<TeamData>().unwrap(), chelsea());

        // Writing what was read gives the same json.
        assert_eq!(j.encode_message(&message).await.unwrap(), bytes);
    })
}

#[test]
fn any_list_with_an_unknown_type_id_fails() {
    let ctx = ctx();
    let err = block_on(Json::new(&ctx).decode_message(
        br#"{"payload":{"@type":"[]interface {}","@values":[{"@type":"test.Nope","Id":1}]}}"#,
    ))
    .unwrap_err();
    assert!(
        matches!(&err, Error::Json(JsonError::UnknownTypeId(id)) if id == "test.Nope"),
        "{err}"
    );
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

// ============================================================== nested polymorphism (J1)

#[derive(Serialize, Deserialize, Debug)]
struct Envelope {
    id: u32,
    body: json::Any,
    items: Vec<json::Any>,
    team: Poly<TeamData>,
}

const CHELSEA: &str = r#""Id":11,"Name":"Chelsea","Players":[]"#;

fn chelsea() -> TeamData {
    TeamData {
        id: 11,
        name: "Chelsea".into(),
        players: vec![],
    }
}

#[test]
fn nested_any_round_trips() {
    block_on(async {
        let ctx = ctx();
        let envelope = Envelope {
            id: 1,
            body: json::Any::new(breakaway(9)),
            items: vec![
                json::Any::new(chelsea()),
                json::Any::new("hi".to_string()),
                json::Any::new(5_i64),
            ],
            team: Poly::new(chelsea()),
        };
        let text = json::to_string(&ctx, &envelope).await.unwrap();
        assert_eq!(
            text,
            format!(
                r#"{{"id":1,"body":{{"@type":"test.TeamData",{BREAKAWAY}}},"items":[{{"@type":"test.TeamData",{CHELSEA}}},"hi",5],"team":{{"@type":"test.TeamData",{CHELSEA}}}}}"#
            )
        );

        let back: Envelope = Json::new(&ctx).decode_slice(text.as_bytes()).await.unwrap();
        assert_eq!(back.id, 1);
        assert_eq!(*back.body.get::<TeamData>().unwrap(), breakaway(9));
        assert_eq!(*back.items[0].get::<TeamData>().unwrap(), chelsea());
        // Primitives carry no type info, so they come back as json values (as in Go).
        assert_eq!(*back.items[1].get::<Value>().unwrap(), js!("hi"));
        assert_eq!(*back.items[2].get::<Value>().unwrap(), js!(5));
        assert_eq!(*back.team, chelsea());

        // The top-level value keeps its own type info and the camelCase option.
        let typed = Json::new(&ctx)
            .polymorphic()
            .camel_case()
            .to_string(&Wrapper {
                inner: json::Any::new(chelsea()),
            })
            .await
            .unwrap();
        assert_eq!(
            typed,
            r#"{"@type":"json::Wrapper","inner":{"@type":"test.TeamData","id":11,"name":"Chelsea","players":[]}}"#
        );
    })
}

#[derive(Serialize, Deserialize, Debug)]
struct Wrapper {
    inner: json::Any,
}

#[test]
fn nested_any_accepts_dollar_type_and_values() {
    block_on(async {
        let ctx = ctx();
        let back: Wrapper = Json::new(&ctx)
            .decode_slice(
                br#"{"inner":{"$type":"[]test.TeamData","$values":[{"Id":2,"Name":"B"}]}}"#,
            )
            .await
            .unwrap();
        let teams = back.inner.get::<Vec<TeamData>>().unwrap();
        assert_eq!(teams[0].name, "B");

        let back: Wrapper = Json::new(&ctx)
            .decode_slice(br#"{"inner":{"$type":"test.TeamData","Id":3,"Name":"C"}}"#)
            .await
            .unwrap();
        assert_eq!(back.inner.get::<TeamData>().unwrap().id, 3);

        let back: Wrapper = Json::new(&ctx)
            .decode_slice(br#"{"inner":null}"#)
            .await
            .unwrap();
        assert!(back.inner.is::<()>());
    })
}

#[test]
fn nested_unknown_type_id_fails() {
    let ctx = ctx();
    let err = block_on(
        Json::new(&ctx).decode_slice::<Wrapper>(br#"{"inner":{"@type":"test.Nope","Id":1}}"#),
    )
    .unwrap_err();
    assert!(
        matches!(&err, Error::Json(JsonError::UnknownTypeId(id)) if id == "test.Nope"),
        "{err}"
    );
}

#[test]
fn nested_unregistered_type_fails_to_encode() {
    let ctx = ctx();
    let err = block_on(json::to_string(
        &ctx,
        &Wrapper {
            inner: json::Any::new(Person {
                name: "x".into(),
                age: 1,
            }),
        },
    ))
    .unwrap_err();
    assert!(
        matches!(&err, Error::Json(JsonError::Unregistered(ty)) if ty.ends_with("Person")),
        "{err}"
    );
}

#[test]
fn poly_rejects_another_registered_type() {
    #[derive(Serialize, Deserialize, Debug)]
    struct Holder {
        team: Poly<TeamData>,
    }
    let ctx = Setup::new()
        .install(
            json::Feature::new()
                .register::<TeamData>("test.TeamData")
                .register::<PlayerData>("test.PlayerData"),
        )
        .build();
    let err = block_on(
        Json::new(&ctx)
            .decode_slice::<Holder>(br#"{"team":{"@type":"test.PlayerData","Id":1,"Name":"A"}}"#),
    )
    .unwrap_err();
    match &err {
        Error::Json(JsonError::WrongTypeId { expected, found }) => {
            assert_eq!(expected, "test.TeamData");
            assert_eq!(found.as_deref(), Some("test.PlayerData"));
        }
        other => panic!("expected WrongTypeId, got {other:?}"),
    }
    let err = block_on(Json::new(&ctx).decode_slice::<Holder>(br#"{"team":{"Id":1,"Name":"A"}}"#))
        .unwrap_err();
    assert!(err.to_string().contains("found none"), "{err}");
}

#[test]
fn nested_any_in_message_payload() {
    block_on(async {
        let ctx = Setup::new()
            .install(
                json::Feature::new()
                    .register::<TeamData>("test.TeamData")
                    .register::<Wrapper>("test.Wrapper"),
            )
            .build();
        let j = Json::new(&ctx);
        let bytes = j
            .encode_message(&Message::new(Wrapper {
                inner: json::Any::new(chelsea()),
            }))
            .await
            .unwrap();
        assert_eq!(
            s(bytes.clone()),
            format!(
                r#"{{"payload":{{"@type":"test.Wrapper","inner":{{"@type":"test.TeamData",{CHELSEA}}}}}}}"#
            )
        );
        let message = j.decode_message(&bytes).await.unwrap();
        let wrapper = message.get::<Wrapper>().unwrap();
        assert_eq!(*wrapper.inner.get::<TeamData>().unwrap(), chelsea());
    })
}

#[test]
fn nested_any_outside_the_codec_fails() {
    let wrapper = Wrapper {
        inner: json::Any::new(chelsea()),
    };
    let err = serde_json::to_string(&wrapper).unwrap_err();
    assert!(err.to_string().contains("no type registry"), "{err}");
    let err = serde_json::from_str::<Wrapper>(r#"{"inner":1}"#).unwrap_err();
    assert!(err.to_string().contains("no type registry"), "{err}");
}

// ============================================================== trait-object fields (J2)

trait Shape: AsAny + std::fmt::Debug {
    fn area(&self) -> f64;
}

#[derive(Serialize, Deserialize, Debug)]
struct Circle {
    r: f64,
}

impl Shape for Circle {
    fn area(&self) -> f64 {
        3.0 * self.r * self.r
    }
}

#[derive(Serialize, Deserialize, Debug)]
struct Square {
    side: f64,
}

impl Shape for Square {
    fn area(&self) -> f64 {
        self.side * self.side
    }
}

#[derive(Serialize, Deserialize, Debug)]
struct Triangle {
    base: f64,
}

impl Shape for Triangle {
    fn area(&self) -> f64 {
        self.base / 2.0
    }
}

#[derive(Serialize, Deserialize, Debug)]
struct Drawing {
    shapes: Vec<Poly<dyn Shape>>,
    focus: Option<Poly<dyn Shape>>,
}

fn shapes_ctx() -> miruken::Context {
    Setup::new()
        .install(
            json::Feature::new()
                .register::<Circle>("geo.Circle")
                .implements(|c: Arc<Circle>| -> Arc<dyn Shape> { c })
                .register::<Square>("geo.Square")
                .implements(|s: Arc<Square>| -> Arc<dyn Shape> { s })
                // Registered, but without the cast to dyn Shape.
                .register::<Triangle>("geo.Triangle"),
        )
        .build()
}

#[test]
fn trait_object_fields_round_trip() {
    block_on(async {
        let ctx = shapes_ctx();
        let drawing = Drawing {
            shapes: vec![
                Poly::from_arc(Arc::new(Circle { r: 1.0 }) as Arc<dyn Shape>),
                Poly::from_arc(Arc::new(Square { side: 2.0 }) as Arc<dyn Shape>),
            ],
            focus: None,
        };
        let text = json::to_string(&ctx, &drawing).await.unwrap();
        assert_eq!(
            text,
            r#"{"shapes":[{"@type":"geo.Circle","r":1.0},{"@type":"geo.Square","side":2.0}],"focus":null}"#
        );
        let back: Drawing = json::from_slice(&ctx, text.as_bytes()).await.unwrap();
        let areas: Vec<f64> = back.shapes.iter().map(|s| s.area()).collect();
        assert_eq!(areas, vec![3.0, 4.0]);
        assert!(back.focus.is_none());

        let back: Drawing = json::from_slice(
            &ctx,
            br#"{"shapes":[],"focus":{"$type":"geo.Square","side":3.0}}"#,
        )
        .await
        .unwrap();
        assert_eq!(back.focus.unwrap().area(), 9.0);
    })
}

#[test]
fn trait_object_field_without_cast_fails() {
    let ctx = shapes_ctx();
    let err = block_on(json::from_slice::<Drawing>(
        &ctx,
        br#"{"shapes":[{"@type":"geo.Triangle","base":1.0}],"focus":null}"#,
    ))
    .unwrap_err();
    match &err {
        Error::Json(JsonError::NotImplemented { id, target }) => {
            assert_eq!(id, "geo.Triangle");
            assert!(target.contains("Shape"), "{target}");
        }
        other => panic!("expected NotImplemented, got {other:?}"),
    }
}

#[test]
fn trait_object_field_with_unregistered_type_fails_to_encode() {
    #[derive(Serialize, Debug)]
    struct Hexagon;
    impl Shape for Hexagon {
        fn area(&self) -> f64 {
            0.0
        }
    }
    let ctx = shapes_ctx();
    let drawing = Drawing {
        shapes: vec![Poly::from_arc(Arc::new(Hexagon) as Arc<dyn Shape>)],
        focus: None,
    };
    let err = block_on(json::to_string(&ctx, &drawing)).unwrap_err();
    assert!(
        matches!(&err, Error::Json(JsonError::Unregistered(ty)) if ty.ends_with("Hexagon")),
        "{err}"
    );
}

// --- type ids from `#[creates]` (Q5: Go's `GoPolymorphism` through `creates.It`) ------

/// Supplies `Person` for ids the registry lacks, as Go's handlers supply prototypes.
#[derive(Default)]
struct PersonTypes;

#[handler]
impl PersonTypes {
    #[creates(key = "test.Person", key = "test.Human")]
    fn person() -> json::JsonType {
        json::JsonType::of::<Person>()
    }

    /// Something other than a `JsonType` under an id: ignored by the codec.
    #[creates(key = "test.Robot")]
    fn robot() -> String {
        "beep".into()
    }
}

fn creates_ctx() -> miruken::Context {
    Setup::new()
        .install(json::Feature::new())
        .handler::<PersonTypes>()
        .build()
}

#[test]
fn from_json_type_id_from_creates() {
    let ctx = creates_ctx();
    let late: Instance = block_on(
        Json::new(&ctx).decode_slice_any(br#"{"@type":"test.Person","Name":"Ann","Age":30}"#),
    )
    .unwrap();
    let person = late.get::<Person>().unwrap();
    assert_eq!((person.name.as_str(), person.age), ("Ann", 30));

    // Several keys on one method, Go's pointer names, and `$type`.
    for id in ["test.Human", "*test.Person"] {
        let body = format!(r#"{{"$type":"{id}","Name":"Bo","Age":4}}"#);
        let late = block_on(Json::new(&ctx).decode_slice_any(body.as_bytes())).unwrap();
        assert_eq!(late.get::<Person>().unwrap().name, "Bo", "{id}");
    }

    // An array id asks for its element.
    let many: Instance = block_on(Json::new(&ctx).decode_slice_any(
        br#"{"@type":"[]test.Person","@values":[{"Name":"A","Age":1},{"Name":"B","Age":2}]}"#,
    ))
    .unwrap();
    let people = many.get::<Vec<Person>>().unwrap();
    assert_eq!(people.len(), 2);
    assert_eq!(people[1].name, "B");
}

#[test]
fn from_json_nested_and_message_type_ids_from_creates() {
    #[derive(Deserialize)]
    struct Envelope {
        body: json::Any,
    }

    let ctx = creates_ctx();
    let envelope: Envelope = block_on(
        Json::new(&ctx).decode_slice(br#"{"body":{"@type":"test.Person","Name":"Cy","Age":7}}"#),
    )
    .unwrap();
    assert_eq!(envelope.body.get::<Person>().unwrap().age, 7);

    let message = block_on(
        Json::new(&ctx)
            .decode_message(br#"{"payload":{"@type":"test.Person","Name":"Di","Age":9}}"#),
    )
    .unwrap();
    assert_eq!(message.get::<Person>().unwrap().name, "Di");

    let items = block_on(Json::new(&ctx).decode_slice_many_any(
        br#"[{"@type":"test.Person","Name":"Ed","Age":1},{"@type":"test.TeamData","Id":1,"Name":"x"}]"#,
    ));
    // `test.TeamData` isn't registered here and nothing creates it.
    assert!(
        matches!(&items, Err(Error::Json(JsonError::UnknownTypeId(id))) if id == "test.TeamData"),
        "{items:?}"
    );
}

#[test]
fn from_json_type_ids_nothing_creates_are_unknown() {
    let ctx = creates_ctx();
    for id in ["test.Robot", "test.Alien"] {
        let body = format!(r#"{{"@type":"{id}"}}"#);
        let err = block_on(Json::new(&ctx).decode_slice_any(body.as_bytes())).unwrap_err();
        assert!(
            matches!(&err, Error::Json(JsonError::UnknownTypeId(found)) if found == id),
            "{err}"
        );
    }
}

/// Go's static type names (`api.GoPolymorphism.Static`) round-trip.
#[test]
fn go_primitive_type_ids_round_trip() {
    let ctx = ctx();
    let cases: Vec<(Instance, &str)> = vec![
        (
            Instance::new(vec![1i64, 2]),
            r#"{"@type":"[]int","@values":[1,2]}"#,
        ),
        (
            Instance::new(vec!["a".to_string()]),
            r#"{"@type":"[]string","@values":["a"]}"#,
        ),
        (
            Instance::new(vec![true]),
            r#"{"@type":"[]bool","@values":[true]}"#,
        ),
        (
            Instance::new(vec![1.5f64]),
            r#"{"@type":"[]float64","@values":[1.5]}"#,
        ),
        (
            Instance::new(vec![json::Any::new(js!("k")), json::Any::new(())]),
            r#"{"@type":"[]interface {}","@values":["k",null]}"#,
        ),
    ];
    for (value, expected) in cases {
        let bytes = block_on(Json::new(&ctx).to_vec_any(&value)).unwrap();
        assert_eq!(s(bytes.clone()), expected);
        let back = block_on(Json::new(&ctx).decode_slice_any(&bytes)).unwrap();
        assert_eq!(back.type_name(), value.type_name(), "{expected}");
    }
    // A `Vec<Value>` is written as Go's `[]any` too, which comes back as `Vec<json::Any>`.
    let values = Instance::new(vec![js!({"k": 1})]);
    let bytes = block_on(Json::new(&ctx).to_vec_any(&values)).unwrap();
    assert_eq!(
        s(bytes.clone()),
        r#"{"@type":"[]interface {}","@values":[{"k":1}]}"#
    );
    let back = block_on(Json::new(&ctx).decode_slice_any(&bytes)).unwrap();
    let back = back.get::<Vec<json::Any>>().unwrap();
    assert_eq!(*back[0].get::<Value>().unwrap(), js!({"k": 1}));
    let ints = block_on(Json::new(&ctx).decode_slice_any(br#"{"@type":"[]int64","@values":[3]}"#))
        .unwrap();
    assert_eq!(*ints.get::<Vec<i64>>().unwrap(), [3]);
    let u8s = block_on(Json::new(&ctx).decode_slice_any(br#"{"@type":"[]uint8","@values":[3]}"#))
        .unwrap();
    assert_eq!(*u8s.get::<Vec<u8>>().unwrap(), [3]);
}
