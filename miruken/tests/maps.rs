//! `maps`: ports miruken-go `maps/test/maps_test.go` (It: Out, Into, IntoPtr, Open,
//! ToMap, FromMap, Format, All, Invalid; Format: StartsWith, EndsWith, Pattern), plus
//! format params, the `*` rule, `map_from` and `map_all`.

use std::any::Any;
use std::collections::HashMap;

use miruken::maps::{Direction, Format, FormatRule};
use miruken::{block_on, handler, Error, HandleContext, Instance, Key, Setup};

#[derive(Debug, Clone, PartialEq)]
struct PlayerEntity {
    id: i32,
    name: String,
}

#[derive(Debug, Default, Clone, PartialEq)]
struct PlayerData {
    id: i32,
    name: String,
}

fn entity(id: i32, name: &str) -> PlayerEntity {
    PlayerEntity {
        id,
        name: name.into(),
    }
}

fn data(id: i32, name: &str) -> PlayerData {
    PlayerData {
        id,
        name: name.into(),
    }
}

// --- EntityMapper ------------------------------------------------------------------

/// Go's `EntityMapper`.
#[derive(Default)]
struct EntityMapper;

#[handler]
impl EntityMapper {
    /// Go: `MapIntoPlayerData`, which fills the target when there is one. Declared
    /// first: without a target (`map`) it doesn't apply and the next method answers.
    #[maps]
    fn map_into_player_data(entity: &PlayerEntity, data: &mut PlayerData) {
        data.id = entity.id;
        data.name = entity.name.clone();
    }

    /// Go: `MapPlayerData`.
    #[maps]
    fn map_player_data(entity: &PlayerEntity) -> PlayerData {
        data(entity.id, &entity.name)
    }

    /// Go: `ToPlayerMap`.
    #[maps]
    fn to_player_map(entity: &PlayerEntity) -> HashMap<String, String> {
        HashMap::from([
            ("Id".to_string(), entity.id.to_string()),
            ("Name".to_string(), entity.name.clone()),
        ])
    }

    /// Go: `FromPlayerMap`.
    #[maps]
    fn from_player_map(data: &HashMap<String, String>) -> Result<PlayerEntity, Error> {
        let id = data
            .get("Id")
            .and_then(|id| id.parse().ok())
            .ok_or_else(|| Error::Invalid("no Id".into()))?;
        let name = data.get("Name").cloned().unwrap_or_default();
        Ok(PlayerEntity { id, name })
    }
}

fn entity_ctx() -> miruken::Context {
    Setup::new().handler::<EntityMapper>().build()
}

#[test]
fn out() {
    block_on(async {
        let ctx = entity_ctx();
        let data: PlayerData = ctx.map(&entity(1, "Tim Howard")).await.unwrap();
        assert_eq!(data, self::data(1, "Tim Howard"));
    })
}

#[test]
fn into_fills_the_target_in_place() {
    block_on(async {
        let ctx = entity_ctx();
        let mut data = PlayerData::default();
        ctx.map_into(&entity(2, "David Silva"), &mut data)
            .await
            .unwrap();
        assert_eq!(data, self::data(2, "David Silva"));
    })
}

/// Go's `IntoPtr` fills a target through a method that returns a value: with no
/// `&mut` method, the returned value replaces the target.
#[test]
fn into_replaces_the_target_with_a_returned_value() {
    #[derive(Default)]
    struct ValueMapper;

    #[handler]
    impl ValueMapper {
        #[maps]
        fn map(entity: &PlayerEntity) -> PlayerData {
            PlayerData {
                id: entity.id,
                name: entity.name.to_uppercase(),
            }
        }
    }

    block_on(async {
        let ctx = Setup::new().handler::<ValueMapper>().build();
        let mut data = self::data(0, "old");
        ctx.map_into(&entity(3, "Franz Beckenbauer"), &mut data)
            .await
            .unwrap();
        assert_eq!(data, self::data(3, "FRANZ BECKENBAUER"));
    })
}

#[test]
fn into_nothing_is_not_handled() {
    block_on(async {
        let ctx = entity_ctx();
        let mut n = 0u32;
        assert!(matches!(
            ctx.map_into(&entity(1, "x"), &mut n).await,
            Err(Error::NotHandled { .. })
        ));
        assert_eq!(n, 0);
    })
}

/// Go's `OpenMapper`: one method for any source and target.
#[derive(Default)]
struct OpenMapper;

#[handler]
impl OpenMapper {
    #[maps]
    fn map(source: &dyn Any, ctx: &HandleContext<'_>) -> Option<Instance> {
        let entity = source.downcast_ref::<PlayerEntity>()?;
        match ctx.key() {
            Key::Pair(_, target) if target.is::<PlayerData>() => {
                Some(Instance::new(data(entity.id, &entity.name)))
            }
            _ => None,
        }
    }
}

#[test]
fn open() {
    block_on(async {
        let ctx = Setup::new().handler::<OpenMapper>().build();
        let data: PlayerData = ctx.map(&entity(1, "Tim Howard")).await.unwrap();
        assert_eq!(data, self::data(1, "Tim Howard"));
        assert!(matches!(
            ctx.map::<String>(&entity(1, "Tim Howard")).await,
            Err(Error::NotHandled { .. })
        ));
        assert!(ctx.map::<PlayerData>(&7).await.is_err());
    })
}

#[test]
fn to_map() {
    block_on(async {
        let ctx = entity_ctx();
        let map: HashMap<String, String> = ctx.map(&entity(1, "Marco Royce")).await.unwrap();
        assert_eq!(map["Id"], "1");
        assert_eq!(map["Name"], "Marco Royce");
    })
}

#[test]
fn from_map() {
    block_on(async {
        let ctx = entity_ctx();
        let map = HashMap::from([
            ("Id".to_string(), "2".to_string()),
            ("Name".to_string(), "George Best".to_string()),
        ]);
        let entity: PlayerEntity = ctx.map(&map).await.unwrap();
        assert_eq!(entity, self::entity(2, "George Best"));
    })
}

#[test]
fn all() {
    block_on(async {
        let ctx = entity_ctx();
        let entities = [
            entity(1, "Christian Pulisic"),
            entity(2, "Weston Mckennie"),
            entity(3, "Josh Sargent"),
        ];
        let data: Vec<PlayerData> = ctx.map_all(&entities).await.unwrap();
        assert_eq!(
            data,
            [
                self::data(1, "Christian Pulisic"),
                self::data(2, "Weston Mckennie"),
                self::data(3, "Josh Sargent"),
            ]
        );
        let none: Vec<PlayerData> = ctx.map_all::<_, PlayerEntity>(&[]).await.unwrap();
        assert!(none.is_empty());
        assert!(matches!(
            ctx.map_all::<u32, _>(&entities).await,
            Err(Error::NotHandled { .. })
        ));
    })
}

// --- FormatMapper ------------------------------------------------------------------

/// Go's `FormatMapper`.
#[derive(Default)]
struct FormatMapper;

#[handler]
impl FormatMapper {
    #[maps(to = "application/json")]
    fn to_player_json(data: &PlayerData) -> String {
        format!("{{\"id\":{},\"name\":{:?}}}", data.id, data.name)
    }

    #[maps(from = "application/json")]
    fn from_player_json(json: &String) -> Result<PlayerData, Error> {
        parse_player_json(json).ok_or_else(|| Error::Invalid(format!("bad json {json}")))
    }

    #[maps(to = "/hello")]
    fn starts_with(_data: &PlayerData) -> String {
        "startsWith".into()
    }

    #[maps(to = "world/")]
    fn ends_with(_data: &PlayerData) -> String {
        "endsWith".into()
    }

    /// Reads the call's params.
    #[maps(to = "text/csv")]
    fn to_csv(data: &PlayerData, ctx: &HandleContext<'_>) -> String {
        let sep = Format::requested(ctx)
            .and_then(|f| f.get_param("sep"))
            .unwrap_or(",");
        format!("{}{sep}{}", data.id, data.name)
    }
}

/// `{"id":1,"name":"Tim Howard"}`, as `to_player_json` writes it.
fn parse_player_json(json: &str) -> Option<PlayerData> {
    let body = json.strip_prefix("{\"id\":")?.strip_suffix("\"}")?;
    let (id, name) = body.split_once(",\"name\":\"")?;
    Some(data(id.parse().ok()?, name))
}

fn format_ctx() -> miruken::Context {
    Setup::new().handler::<FormatMapper>().build()
}

#[test]
fn format() {
    block_on(async {
        let ctx = format_ctx();
        let data = data(1, "Tim Howard");
        let json: String = ctx.map_to(&data, "application/json").await.unwrap();
        assert_eq!(json, "{\"id\":1,\"name\":\"Tim Howard\"}");

        assert!(matches!(
            ctx.map_to::<String>(&data, Format::to("foo")).await,
            Err(Error::NotHandled { .. })
        ));

        // Go: maps.Into(handler, jsonString, &data2, api.FromJson)
        let mut data2 = PlayerData::default();
        ctx.with_constraint(Format::from("application/json"))
            .map_into(&json, &mut data2)
            .await
            .unwrap();
        assert_eq!(data2, data);

        let data3: PlayerData = ctx.map_from(&json, "application/json").await.unwrap();
        assert_eq!(data3, data);
    })
}

#[test]
fn format_direction_must_match() {
    block_on(async {
        let ctx = format_ctx();
        let json = "{\"id\":1,\"name\":\"x\"}".to_string();
        // A `from` binding doesn't answer a `to` call.
        assert!(ctx
            .map_to::<PlayerData>(&json, "application/json")
            .await
            .is_err());
        assert!(ctx
            .map_from::<String>(&data(1, "x"), "application/json")
            .await
            .is_err());
    })
}

#[test]
fn formats_and_plain_maps_are_separate() {
    block_on(async {
        let ctx = format_ctx();
        // A formatted binding doesn't answer a call without a format..
        assert!(matches!(
            ctx.map::<String>(&data(1, "x")).await,
            Err(Error::NotHandled { .. })
        ));
        // ..and a plain one doesn't answer a call with a format.
        assert!(matches!(
            entity_ctx()
                .map_to::<PlayerData>(&entity(1, "x"), "application/json")
                .await,
            Err(Error::NotHandled { .. })
        ));
    })
}

#[test]
fn format_starts_with() {
    block_on(async {
        let ctx = format_ctx();
        let data = PlayerData::default();
        for format in ["hello", "hellohello", "/hello", "/hel"] {
            let res: String = ctx.map_to(&data, format).await.unwrap();
            assert_eq!(res, "startsWith", "{format}");
        }
        assert!(ctx.map_to::<String>(&data, "hel").await.is_err());
    })
}

#[test]
fn format_ends_with() {
    block_on(async {
        let ctx = format_ctx();
        let data = PlayerData::default();
        for format in ["world", "theworld", "world/"] {
            let res: String = ctx.map_to(&data, format).await.unwrap();
            assert_eq!(res, "endsWith", "{format}");
        }
        assert!(ctx.map_to::<String>(&data, "worldwide").await.is_err());
        assert!(ctx.map_to::<String>(&data, "wor/").await.is_err());
    })
}

#[cfg(feature = "regex")]
#[test]
fn format_pattern() {
    #[derive(Default)]
    struct PatternMapper;

    #[handler]
    impl PatternMapper {
        #[maps(to = r"/J\d+![A-Z]+\d/")]
        fn pattern(_data: &PlayerData) -> String {
            "pattern".into()
        }
    }

    block_on(async {
        let ctx = Setup::new().handler::<PatternMapper>().build();
        let data = PlayerData::default();
        for format in ["J9!P3", "J256!ABC1"] {
            let res: String = ctx.map_to(&data, format).await.unwrap();
            assert_eq!(res, "pattern", "{format}");
        }
        assert!(ctx.map_to::<String>(&data, "J!2").await.is_err());
        assert!(ctx.map_to::<String>(&data, "J85!92").await.is_err());
        // A pattern call matches a binding's plain name.
        let res: String = format_ctx()
            .map_to(&data, r"/^appl\w+/json$/")
            .await
            .unwrap();
        assert!(res.starts_with("{\"id\""));
    })
}

#[test]
fn format_params() {
    block_on(async {
        let ctx = format_ctx();
        let data = data(4, "Ann");
        assert_eq!(
            ctx.map_to::<String>(&data, "text/csv").await.unwrap(),
            "4,Ann"
        );
        let tsv = Format::to("text/csv").param("sep", "\t");
        assert_eq!(tsv.get_param("sep"), Some("\t"));
        assert_eq!(ctx.map_to::<String>(&data, tsv).await.unwrap(), "4\tAnn");
    })
}

#[test]
fn format_all() {
    #[derive(Default)]
    struct AnyFormat;

    #[handler]
    impl AnyFormat {
        #[maps(to = "*")]
        fn any(entity: &PlayerEntity, ctx: &HandleContext<'_>) -> String {
            let format = Format::requested(ctx).map_or("?", Format::name);
            format!("{} as {format}", entity.name)
        }
    }

    block_on(async {
        // A `*` binding answers any format in its direction.
        let ctx = Setup::new().handler::<AnyFormat>().build();
        let res: String = ctx.map_to(&entity(1, "Ann"), "text/x").await.unwrap();
        assert_eq!(res, "Ann as text/x");
        assert!(ctx
            .map_from::<String>(&entity(1, "Ann"), "text/x")
            .await
            .is_err());

        // A `*` call reaches the first binding with a format in its direction.
        let res: String = format_ctx().map_to(&data(1, "Tim"), "*").await.unwrap();
        assert_eq!(res, "{\"id\":1,\"name\":\"Tim\"}");
    })
}

#[test]
fn format_parsing() {
    let f = Format::to("/app");
    assert_eq!(
        (f.name(), f.rule(), f.direction()),
        ("app", FormatRule::StartsWith, Direction::To)
    );
    let f = Format::from("json/");
    assert_eq!(
        (f.name(), f.rule(), f.direction()),
        ("json", FormatRule::EndsWith, Direction::From)
    );
    assert_eq!(Format::to(" * ").rule(), FormatRule::All);
    // `//x//` escapes the slashes.
    let f = Format::to("//x//");
    assert_eq!((f.name(), f.rule()), ("/x/", FormatRule::Equals));
    assert_eq!(Format::to("///").name(), "/");
    assert_eq!(Format::to("x").flip_direction(), Format::from("x"));
    assert_eq!(format!("{:?}", Format::to("/app")), "Format(to \"/app\")");
}

/// Go's `Invalid` case checks handler shapes, which the port rejects at compile time
/// (see `tests/ui`); invalid formats are errors.
#[test]
fn invalid_formats() {
    for format in ["", "  ", "/", "//", "/ /"] {
        assert!(
            matches!(
                Format::parse(Direction::To, format),
                Err(Error::InvalidFormat { .. })
            ),
            "{format:?}"
        );
    }
    #[cfg(feature = "regex")]
    assert!(matches!(
        Format::parse(Direction::To, "/(/"),
        Err(Error::InvalidFormat { .. })
    ));
    #[cfg(not(feature = "regex"))]
    assert!(matches!(
        Format::parse(Direction::To, "/x+/"),
        Err(Error::InvalidFormat { .. })
    ));
    block_on(async {
        assert!(matches!(
            format_ctx().map_to::<String>(&data(1, "x"), "").await,
            Err(Error::InvalidFormat { .. })
        ));
    })
}

#[test]
#[should_panic(expected = "empty format name")]
fn format_to_panics_on_an_invalid_format() {
    let _ = Format::to("");
}

// --- the most specific mapper first (Go's `Policy.Less`) ---------------------------

#[derive(Default)]
struct AnyToString;

#[handler]
impl AnyToString {
    #[maps]
    fn any(_source: &dyn Any) -> String {
        "any".into()
    }
}

#[derive(Default)]
struct EntityToString;

#[handler]
impl EntityToString {
    #[maps]
    fn entity(entity: &PlayerEntity) -> String {
        format!("entity {}", entity.name)
    }
}

/// Maps entities to anything, and anything to a `String`.
#[derive(Default)]
struct HalfOpen;

#[handler]
impl HalfOpen {
    #[maps]
    fn to_anything(entity: &PlayerEntity) -> Instance {
        Instance::new(format!("half {}", entity.name))
    }

    #[maps]
    fn any_to_any(_source: &dyn Any, _ctx: &HandleContext<'_>) -> Option<Instance> {
        None
    }
}

#[test]
fn the_most_specific_mapper_comes_first() {
    block_on(async {
        for ctx in [
            Setup::new()
                .handler::<AnyToString>()
                .handler::<EntityToString>()
                .build(),
            Setup::new()
                .handler::<EntityToString>()
                .handler::<AnyToString>()
                .build(),
        ] {
            let s: String = ctx.map(&entity(1, "Tim")).await.unwrap();
            assert_eq!(s, "entity Tim");
            let s: String = ctx.map(&data(1, "Tim")).await.unwrap();
            assert_eq!(s, "any");
            let all: Vec<String> = ctx
                .policy::<miruken::Maps>()
                .request_all(&entity(1, "Tim"))
                .await
                .unwrap();
            assert_eq!(all, ["entity Tim", "any"]);
        }
        // A pair with one `Any` part comes after an exact pair, before one with two.
        let ctx = Setup::new()
            .handler::<HalfOpen>()
            .handler::<AnyToString>()
            .handler::<EntityToString>()
            .build();
        let s: String = ctx.map(&entity(1, "Tim")).await.unwrap();
        assert_eq!(s, "entity Tim");
        let all: Vec<String> = ctx
            .policy::<miruken::Maps>()
            .request_all(&entity(1, "Tim"))
            .await
            .unwrap();
        assert_eq!(all, ["entity Tim", "half Tim", "any"]);
    })
}
