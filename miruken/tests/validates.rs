//! Validation. Ports miruken-go `validates/test/validates_test.go`.

use std::sync::atomic::{AtomicU32, Ordering};

use miruken::validates::{self, Outcome, Validation};
use miruken::{block_on, handler, Error, Setup};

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

#[derive(Default)]
struct Player {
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

#[derive(Default)]
struct CreateTeam {
    team: Team,
}

#[derive(Default)]
struct RemoveTeam {
    team: Team,
}

impl CreateTeam {
    /// Go: `func (c *CreateTeam) ValidateMe(it *validates.It)`.
    fn validate_me(&self, it: &Validation) {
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
    fn must_have_name_and_age(&self, player: &Player, it: &Validation) {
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
    fn must_be_ten_or_under(&self, player: &Player, it: &Validation) {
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
    fn remove_team(&self, remove: &RemoveTeam, it: &Validation) {
        if remove.team.id == 0 {
            it.add_error("Id", r#""Id" must be greater than 0"#);
        }
    }

    /// Go's `OpenValidator` calls `ValidateMe` on any source that has it; Rust has
    /// no runtime interface checks, so the self-validating type is listed here.
    #[validates]
    fn self_validating(&self, create: &CreateTeam, it: &Validation) {
        create.validate_me(it);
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
    fn remove_team(&self, remove: &RemoveTeam) -> Team {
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
        };
        let outcome = ctx
            .validate_groups(&player, ["Recreational"])
            .await
            .unwrap();
        assert_eq!(outcome.fields(), ["DOB"]);
        assert_eq!(
            outcome.to_string(),
            "DOB: player must be 10 years old or younger"
        );
        assert!(
            ctx.validate(&player).await.unwrap().is_valid(),
            "group not requested"
        );
        assert!(!ctx
            .validate_groups(&player, ["*"])
            .await
            .unwrap()
            .is_valid());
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
        };
        let team: Team = ctx.request(&create).await.unwrap();
        assert_eq!(team.id, 1);
        assert!(team.active);
        assert_eq!(team.coach.unwrap().first_name, "Zinedine");
    })
}

#[test]
fn filter_rejects_command() {
    block_on(async {
        let ctx = filtered();
        let err = ctx
            .request::<Team>(&CreateTeam::default())
            .await
            .unwrap_err();
        assert_eq!(err.to_string(), r#"Name: "Name" is required"#);
        let outcome = outcome_of(err);
        assert_eq!(outcome.fields(), ["Name"]);
        let handler = ctx.require::<TeamHandler>().await.unwrap();
        assert_eq!(handler.0.load(Ordering::SeqCst), 0, "handler never ran");
    })
}

#[test]
fn filter_rejects_another_command() {
    block_on(async {
        let ctx = filtered();
        let err = ctx
            .request::<Team>(&RemoveTeam::default())
            .await
            .unwrap_err();
        assert_eq!(
            outcome_of(err).to_string(),
            r#"Id: "Id" must be greater than 0"#
        );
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
        };
        let err = ctx.request::<Team>(&create).await.unwrap_err();
        assert_eq!(err.to_string(), r#"Name: "Breakaway" is a reserved name"#);
    })
}

/// Output validation: the returned `Team` is validated with group-less validators
/// only, so register a group-less one for `Team`.
#[derive(Default)]
struct ActiveTeamsOnly;

#[handler]
impl ActiveTeamsOnly {
    #[validates]
    fn active(&self, team: &Team, it: &Validation) {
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
