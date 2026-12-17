//! Validation. Ports miruken-go `validates/test/validates_test.go`.
//!
//! Not applicable: "Cannot add path outcome directly". Go panics when an `Outcome` is
//! added as an error; here errors are messages, and nested outcomes are only made by
//! paths, `require_path` and `merge`.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;

use miruken::validates::{Outcome, ValidateMe, Validation, ValidationAware};
use miruken::{
    block_on, handler, handles, validates, Callback, Error, Implements, Key, Policy, PolicyRef,
    Setup, Variance,
};

// --- Outcome ---------------------------------------------------------------------------

#[test]
fn outcome_root_errors() {
    let mut outcome = Outcome::default();
    outcome.add_error("", "player not found");
    assert_eq!(outcome.to_string(), ": player not found");
    assert_eq!(outcome.fields(), [""]);
    assert_eq!(outcome.field_errors(""), ["player not found"]);
}

#[test]
fn outcome_simple_errors() {
    let mut outcome = Outcome::default();
    outcome.add_error("Name", r#""Name" can't be empty"#);
    assert_eq!(outcome.to_string(), r#"Name: "Name" can't be empty"#);
    assert_eq!(outcome.fields(), ["Name"]);
    assert_eq!(outcome.field_errors("Name"), [r#""Name" can't be empty"#]);
}

#[test]
fn outcome_nested_errors() {
    let mut outcome = Outcome::default();
    outcome.add_error("Company.Name", r#""Name" can't be empty"#);
    assert_eq!(
        outcome.to_string(),
        r#"Company: (Name: "Name" can't be empty)"#
    );
    assert_eq!(outcome.fields(), ["Company"]);
    let company = outcome.path("Company").unwrap();
    assert_eq!(company.to_string(), r#"Name: "Name" can't be empty"#);
    assert_eq!(company.fields(), ["Name"]);
    assert_eq!(
        outcome.field_errors("Company.Name"),
        [r#""Name" can't be empty"#]
    );
}

#[test]
fn outcome_mixed_errors() {
    let mut outcome = Outcome::default();
    outcome.add_error("Name", r#""Name" can't be empty"#);
    outcome.add_error("Company.Name", r#""Name" can't be empty"#);
    assert_eq!(
        outcome.to_string(),
        r#"Company: (Name: "Name" can't be empty); Name: "Name" can't be empty"#
    );
    assert_eq!(outcome.fields(), ["Company", "Name"]);
    assert_eq!(outcome.field_errors("Name"), [r#""Name" can't be empty"#]);
    assert_eq!(
        outcome.field_errors("Company.Name"),
        [r#""Name" can't be empty"#]
    );
}

#[test]
fn outcome_collection_errors() {
    let mut outcome = Outcome::default();
    outcome.add_error("Players[0]", r#""Players[0]" can't be empty"#);
    assert_eq!(
        outcome.to_string(),
        r#"Players: (0: "Players[0]" can't be empty)"#
    );
    assert_eq!(outcome.fields(), ["Players"]);
    let players = outcome.path("Players").unwrap();
    assert_eq!(players.to_string(), r#"0: "Players[0]" can't be empty"#);
    assert_eq!(
        outcome.field_errors("Players[0]"),
        [r#""Players[0]" can't be empty"#]
    );
    assert_eq!(
        outcome.field_errors("Players.0"),
        [r#""Players[0]" can't be empty"#]
    );
}

#[test]
fn outcome_merges() {
    let mut a = Outcome::default();
    a.add_error("Name", "a");
    let mut b = Outcome::default();
    b.add_error("Name", "b");
    b.add_error("Coach.License", "c");
    a.merge(b);
    assert_eq!(a.to_string(), "Coach: (License: c); Name: a, b");
    assert!(Outcome::default().is_valid());
}

// --- validators ------------------------------------------------------------------------

/// Go's `Model`, embedded by the sources that keep their validation outcome.
#[derive(Default)]
struct Model(Mutex<Option<Outcome>>);

impl Model {
    fn set(&self, outcome: Outcome) {
        *self.0.lock().unwrap() = Some(outcome);
    }

    fn outcome(&self) -> Option<Outcome> {
        self.0.lock().unwrap().clone()
    }
}

#[derive(Default, Implements)]
#[implements(dyn ValidationAware)]
struct Player {
    model: Model,
    first_name: &'static str,
    last_name: &'static str,
    /// Go uses a DOB and `age.Age`; an age keeps the test deterministic.
    age: Option<u32>,
}

#[derive(Clone, Debug, Default)]
struct Coach {
    first_name: &'static str,
    license: &'static str,
}

#[derive(Clone, Debug, Default)]
struct Team {
    id: u32,
    active: bool,
    name: &'static str,
    coach: Option<Coach>,
}

#[derive(Default, Implements)]
#[implements(dyn ValidationAware)]
struct CreateTeam {
    model: Model,
    team: Team,
}

#[derive(Default, Implements)]
#[implements(dyn ValidationAware)]
struct RemoveTeam {
    model: Model,
    team: Team,
}

impl ValidationAware for Player {
    fn set_validation_outcome(&self, outcome: Outcome) {
        self.model.set(outcome);
    }
}

impl ValidationAware for CreateTeam {
    fn set_validation_outcome(&self, outcome: Outcome) {
        self.model.set(outcome);
    }
}

impl ValidationAware for RemoveTeam {
    fn set_validation_outcome(&self, outcome: Outcome) {
        self.model.set(outcome);
    }
}

impl ValidateMe for CreateTeam {
    fn validate(&self, it: &Validation) {
        if self.team.name == "Breakaway" {
            it.add_error("Name", r#""Breakaway" is a reserved name"#);
        }
    }
}

#[derive(Default)]
struct PlayerValidator;

#[handler]
impl PlayerValidator {
    #[validates]
    fn must_have_name_and_age(player: &Player, it: &Validation) {
        if player.first_name.is_empty() {
            it.add_error("FirstName", r#""First Name" is required"#);
        }
        if player.last_name.is_empty() {
            it.add_error("LastName", r#""Last Name" is required"#);
        }
        if player.age.is_none() {
            it.add_error("DOB", r#""DOB" is required"#);
        }
    }

    /// Go: `_ *struct{ validates.Group `name:"Recreational"` }`
    #[validates(group = "Recreational")]
    fn must_be_ten_or_under(player: &Player, it: &Validation) {
        if player.age.is_some_and(|age| age > 10) {
            it.add_error("DOB", "player must be 10 years old or younger");
        }
    }
}

#[derive(Default)]
struct TeamValidator;

impl TeamValidator {
    fn must_have_name(&self, team: &Team, it: &Validation) {
        if team.name.is_empty() {
            it.add_error("Name", r#""Name" is required"#);
        }
    }

    fn must_have_licensed_coach(&self, team: &Team, it: &Validation) {
        match &team.coach {
            None => it.add_error("Coach", r#""Coach" is required"#),
            Some(coach) if coach.license.is_empty() => {
                it.add_error("Coach.License", "licensed Coach is required")
            }
            Some(_) => {}
        }
    }
}

#[handler]
impl TeamValidator {
    #[validates(group = "ECNL")]
    fn team(&self, team: &Team, it: &Validation) {
        self.must_have_licensed_coach(team, it);
    }

    #[validates]
    fn create_team(&self, create: &CreateTeam, it: &Validation) {
        self.must_have_name(&create.team, it);
        if it.in_group("ECNL") {
            self.must_have_licensed_coach(&create.team, it);
        }
    }

    #[validates]
    fn remove_team(remove: &RemoveTeam, it: &Validation) {
        if remove.team.id == 0 {
            it.add_error("Id", r#""Id" must be greater than 0"#);
        }
    }
}

#[derive(Default)]
struct TeamHandler(AtomicU32);

#[handler(single)]
impl TeamHandler {
    #[handles]
    fn create_team(&self, create: &CreateTeam) -> Team {
        Team {
            id: self.0.fetch_add(1, Ordering::SeqCst) + 1,
            active: true,
            ..create.team.clone()
        }
    }

    #[handles]
    fn remove_team(remove: &RemoveTeam) -> Team {
        Team {
            active: false,
            ..remove.team.clone()
        }
    }
}

fn setup() -> Setup {
    Setup::new()
        .handler::<PlayerValidator>()
        .handler::<TeamValidator>()
        .handler::<TeamHandler>()
        .validate_me::<CreateTeam>()
        .implements::<Player>()
        .implements::<CreateTeam>()
        .implements::<RemoveTeam>()
}

#[test]
fn validates_default() {
    block_on(async {
        let ctx = setup().build();
        let player = Player {
            age: Some(17),
            ..Player::default()
        };
        let outcome = ctx.validate(&player).await.unwrap();
        assert!(!outcome.is_valid());
        assert_eq!(player.model.outcome().as_ref(), Some(&outcome));
        assert_eq!(outcome.fields(), ["FirstName", "LastName"]);
        assert_eq!(
            outcome.to_string(),
            r#"FirstName: "First Name" is required; LastName: "Last Name" is required"#
        );
    })
}

#[test]
fn validates_group() {
    block_on(async {
        let ctx = setup().build();
        let player = Player {
            first_name: "Matthew",
            last_name: "Dudley",
            age: Some(17),
            ..Player::default()
        };
        let outcome = ctx
            .validate_groups(&player, ["Recreational"])
            .await
            .unwrap();
        assert_eq!(player.model.outcome().as_ref(), Some(&outcome));
        assert_eq!(outcome.fields(), ["DOB"]);
        assert_eq!(
            outcome.to_string(),
            "DOB: player must be 10 years old or younger"
        );
        assert!(
            ctx.validate(&player).await.unwrap().is_valid(),
            "group not requested"
        );
        assert_eq!(
            player.model.outcome(),
            Some(Outcome::default()),
            "the latest outcome replaces the last"
        );
        assert!(!ctx
            .validate_groups(&player, ["*"])
            .await
            .unwrap()
            .is_valid());
    })
}

struct Sample;

/// Records which of these ran.
#[derive(Default)]
struct GroupRules;

#[handler]
impl GroupRules {
    #[validates]
    fn no_group(_: &Sample, it: &Validation) {
        it.add_error("none", "ran");
    }

    #[validates(group = "A")]
    fn a(_: &Sample, it: &Validation) {
        it.add_error("a", "ran");
    }

    #[validates(group = "B")]
    fn b(_: &Sample, it: &Validation) {
        it.add_error("b", "ran");
    }

    #[validates(group = "A", group = "B")]
    fn both(_: &Sample, it: &Validation) {
        it.add_error("both", "ran");
    }

    #[validates(group = "*")]
    fn every(_: &Sample, it: &Validation) {
        it.add_error("every", "ran");
    }
}

#[test]
fn groups_run_only_their_validators() {
    block_on(async {
        // Through an inferred handler and through an instance.
        for setup in [
            Setup::new().handler::<GroupRules>(),
            Setup::new().without_inference().instance(GroupRules),
        ] {
            let ctx = setup.build();
            let outcome = ctx.validate(&Sample).await.unwrap();
            assert_eq!(outcome.fields(), ["none"]);
            for (groups, ran) in [
                (vec![], vec!["none"]),
                (vec!["A"], vec!["a", "both", "every"]),
                (vec!["B"], vec!["b", "both", "every"]),
                (vec!["A", "B"], vec!["a", "b", "both", "every"]),
                (vec!["*"], vec!["a", "b", "both", "every"]),
                (vec!["C"], vec!["every"]),
            ] {
                let outcome = ctx.validate_groups(&Sample, groups.clone()).await.unwrap();
                assert_eq!(outcome.fields(), ran, "groups {groups:?}");
            }
        }
    })
}

/// The rule belongs to the groups of any callback, not only to validation.
struct Audits;

impl Policy for Audits {
    const VARIANCE: Variance = Variance::Contravariant;
}

#[derive(Default)]
struct Auditor;

#[handler]
impl Auditor {
    #[policy(Audits)]
    fn no_group(log: &Mutex<Vec<&'static str>>) {
        log.lock().unwrap().push("none");
    }

    #[policy(Audits, group = "A")]
    fn a(log: &Mutex<Vec<&'static str>>) {
        log.lock().unwrap().push("a");
    }

    #[policy(Audits, named = "n")]
    fn named(log: &Mutex<Vec<&'static str>>) {
        log.lock().unwrap().push("named");
    }

    #[policy(Audits, group = "A", named = "n")]
    fn named_a(log: &Mutex<Vec<&'static str>>) {
        log.lock().unwrap().push("named a");
    }
}

#[test]
fn groups_of_a_custom_policy() {
    block_on(async {
        let ctx = Setup::new().handler::<Auditor>().build();
        for (group, name, ran) in [
            (None, None, vec!["none", "named"]),
            (Some("A"), None, vec!["a", "named a"]),
            (Some("*"), None, vec!["a", "named a"]),
            (Some("B"), None, vec![]),
            (None, Some("n"), vec!["named"]),
            (Some("A"), Some("n"), vec!["named a"]),
        ] {
            let log = Mutex::new(Vec::<&str>::new());
            let mut cb = Callback::with_input(PolicyRef::of::<Audits>(), Key::of_val(&log), &log);
            if let Some(group) = group {
                cb = cb.group(group);
            }
            if let Some(name) = name {
                cb = cb.constrain(miruken::constraint::Named::new(name));
            }
            let result = ctx.handle(&mut cb, true).await;
            assert_eq!(result.is_handled(), !ran.is_empty());
            assert_eq!(log.into_inner().unwrap(), ran, "{group:?} {name:?}");
        }
    })
}

#[test]
fn nothing_to_validate_is_valid() {
    block_on(async {
        let ctx = setup().build();
        assert!(ctx.validate(&42u8).await.unwrap().is_valid());
        // Validators are not command handlers.
        assert!(ctx.command(&Player::default()).await.is_err());
    })
}

// --- the validation filter ----------------------------------------------------------------

fn filtered() -> miruken::Context {
    setup().filter_spec(validates::filter_output()).build()
}

fn outcome_of(err: Error) -> Outcome {
    match err {
        Error::Validation(outcome) => *outcome,
        other => panic!("expected a validation error, got {other:?}"),
    }
}

#[test]
fn filter_accepts_command() {
    block_on(async {
        let ctx = filtered();
        let create = CreateTeam {
            team: Team {
                name: "Liverpool",
                coach: Some(Coach {
                    first_name: "Zinedine",
                    license: "A",
                }),
                ..Team::default()
            },
            ..CreateTeam::default()
        };
        let team: Team = ctx.request(&create).await.unwrap();
        assert_eq!(create.model.outcome(), Some(Outcome::default()));
        assert_eq!(team.id, 1);
        assert!(team.active);
        assert_eq!(team.coach.unwrap().first_name, "Zinedine");
    })
}

#[test]
fn filter_rejects_command() {
    block_on(async {
        let ctx = filtered();
        let create = CreateTeam::default();
        let err = ctx.request::<Team>(&create).await.unwrap_err();
        assert_eq!(err.to_string(), r#"Name: "Name" is required"#);
        let outcome = outcome_of(err);
        assert_eq!(outcome.fields(), ["Name"]);
        assert_eq!(create.model.outcome(), Some(outcome));
        let handler = ctx.require::<TeamHandler>().await.unwrap();
        assert_eq!(handler.0.load(Ordering::SeqCst), 0, "handler never ran");
    })
}

#[test]
fn filter_rejects_another_command() {
    block_on(async {
        let ctx = filtered();
        let remove = RemoveTeam::default();
        let err = ctx.request::<Team>(&remove).await.unwrap_err();
        let outcome = outcome_of(err);
        assert_eq!(outcome.to_string(), r#"Id: "Id" must be greater than 0"#);
        assert_eq!(remove.model.outcome(), Some(outcome));
    })
}

#[test]
fn filter_uses_self_validation() {
    block_on(async {
        let ctx = filtered();
        let create = CreateTeam {
            team: Team {
                name: "Breakaway",
                coach: Some(Coach {
                    first_name: "Frank",
                    license: "B",
                }),
                ..Team::default()
            },
            ..CreateTeam::default()
        };
        let err = ctx.request::<Team>(&create).await.unwrap_err();
        assert_eq!(err.to_string(), r#"Name: "Breakaway" is a reserved name"#);
        assert_eq!(create.model.outcome(), Some(outcome_of(err)));
    })
}

// --- self-validating and outcome-aware types ----------------------------------------------

/// A self-validating type that declares its traits, as `OpenValidator` needs.
#[derive(Default, Implements)]
#[implements(dyn ValidateMe, dyn ValidationAware)]
struct Rename {
    model: Model,
    name: &'static str,
}

impl ValidateMe for Rename {
    fn validate(&self, it: &Validation) {
        if self.name.is_empty() {
            it.add_error("Name", "required");
        }
        if it.in_group("Strict") && self.name.len() < 3 {
            it.add_error("Name", "too short");
        }
    }
}

impl ValidationAware for Rename {
    fn set_validation_outcome(&self, outcome: Outcome) {
        self.model.set(outcome);
    }
}

#[test]
fn validate_me_is_registered_once_per_type() {
    block_on(async {
        let ctx = Setup::new()
            .validate_me::<Rename>()
            .validate_me::<Rename>()
            .validate_me::<CreateTeam>()
            .build();
        let rename = Rename::default();
        let outcome = ctx.validate(&rename).await.unwrap();
        assert_eq!(outcome.to_string(), "Name: required");
        assert!(ctx.command(&rename).await.is_err(), "not a command handler");
        assert_eq!(rename.model.outcome(), None, "ValidationAware not declared");
    })
}

/// Runs the rules of `Rename` in a group: `validate_me` has none.
#[validates(group = "Strict")]
fn strict_rename(rename: &Rename, it: &Validation) {
    rename.validate(it);
}

#[test]
fn validate_me_has_no_group() {
    block_on(async {
        let ctx = Setup::new().validate_me::<Rename>().build();
        let rename = Rename::default();
        assert!(!ctx.validate(&rename).await.unwrap().is_valid());
        for group in ["Strict", "*"] {
            let outcome = ctx.validate_groups(&rename, [group]).await.unwrap();
            assert!(outcome.is_valid(), "group {group}");
        }
    })
}

#[test]
fn validate_me_in_a_group_sees_it() {
    block_on(async {
        let ctx = Setup::new()
            .validate_me::<Rename>()
            .handler::<strict_rename>()
            .build();
        let rename = Rename {
            name: "ab",
            ..Rename::default()
        };
        assert!(ctx.validate(&rename).await.unwrap().is_valid());
        let strict = ctx.validate_groups(&rename, ["Strict"]).await.unwrap();
        assert_eq!(strict.to_string(), "Name: too short");
    })
}

#[test]
fn validate_me_works_without_inference() {
    block_on(async {
        let ctx = Setup::new()
            .without_inference()
            .validate_me::<Rename>()
            .build();
        assert!(!ctx.validate(&Rename::default()).await.unwrap().is_valid());
    })
}

/// Go's `OpenValidator`: one validator for every type declaring `dyn ValidateMe`.
#[validates]
fn open_validator(target: &dyn ValidateMe, it: &Validation) {
    target.validate(it);
}

#[test]
fn open_validator_validates_declared_types() {
    block_on(async {
        let ctx = Setup::new()
            .handler::<open_validator>()
            .implements::<Rename>()
            .build();
        let rename = Rename::default();
        let outcome = ctx.validate(&rename).await.unwrap();
        assert_eq!(outcome.to_string(), "Name: required");
        assert_eq!(rename.model.outcome(), Some(outcome));
        // `CreateTeam` is self-validating but doesn't declare it.
        let create = CreateTeam {
            team: Team {
                name: "Breakaway",
                ..Team::default()
            },
            ..CreateTeam::default()
        };
        assert!(ctx.validate(&create).await.unwrap().is_valid());
    })
}

#[validates]
fn broken_validator(_rename: &Rename, _it: &Validation) -> Result<(), Error> {
    Err(Error::Invalid("rules not loaded".into()))
}

#[test]
fn failed_validation_sets_no_outcome() {
    block_on(async {
        let ctx = Setup::new()
            .handler::<broken_validator>()
            .implements::<Rename>()
            .build();
        let rename = Rename::default();
        let err = ctx.validate(&rename).await.unwrap_err();
        assert_eq!(err.to_string(), "rules not loaded");
        assert_eq!(rename.model.outcome(), None);
    })
}

#[handles]
fn rename(_create: &CreateTeam) -> Rename {
    Rename {
        name: "Liverpool",
        ..Rename::default()
    }
}

#[test]
fn output_validation_sets_the_outcome_on_the_result() {
    block_on(async {
        let setup = || {
            Setup::new()
                .handler::<rename>()
                .implements::<Rename>()
                .validate_me::<Rename>()
        };
        let create = CreateTeam::default();
        let ctx = setup().filter_spec(validates::filter_output()).build();
        let renamed: Rename = ctx.request(&create).await.unwrap();
        assert_eq!(renamed.model.outcome(), Some(Outcome::default()));

        let ctx = setup().filter_spec(validates::filter()).build();
        let renamed: Rename = ctx.request(&create).await.unwrap();
        assert_eq!(renamed.model.outcome(), None, "only the input is validated");
    })
}

/// Output validation: the returned `Team` is validated with group-less validators
/// only, so register a group-less one for `Team`.
#[derive(Default)]
struct ActiveTeamsOnly;

#[handler]
impl ActiveTeamsOnly {
    #[validates]
    fn active(team: &Team, it: &Validation) {
        if !team.active {
            it.add_error("Active", "team must be active");
        }
    }
}

#[test]
fn filter_validates_output() {
    block_on(async {
        let ctx = setup()
            .handler::<ActiveTeamsOnly>()
            .filter_spec(validates::filter_output())
            .build();
        let remove = RemoveTeam {
            team: Team {
                id: 3,
                active: true,
                ..Team::default()
            },
            ..RemoveTeam::default()
        };
        let err = ctx.request::<Team>(&remove).await.unwrap_err();
        assert_eq!(err.to_string(), "Active: team must be active");

        // Without output validation the same request succeeds.
        let ctx = setup()
            .handler::<ActiveTeamsOnly>()
            .filter_spec(validates::filter())
            .build();
        assert!(!ctx.request::<Team>(&remove).await.unwrap().active);
    })
}
