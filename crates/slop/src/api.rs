use slop_cellar::api as cellar;
use slop_core::api::{Command, doctor::Check, units::Unit};
use slop_policy::api as policy;
use slop_secrets::api as secrets;
use slop_serve::api as serve;
use slop_session::api as session;
use slop_setup::api as setup;
use slop_spine::api as spine;
use slop_tools::api as tools;
use slop_transcripts::api as transcripts;

type Module = (
    &'static [&'static [Command]],
    &'static [Check],
    &'static [Unit],
);

pub const MODULES: &[Module] = &[
    (session::COMMANDS, session::CHECKS, session::UNITS),
    (spine::COMMANDS, spine::CHECKS, spine::UNITS),
    (policy::COMMANDS, policy::CHECKS, policy::UNITS),
    (secrets::COMMANDS, secrets::CHECKS, secrets::UNITS),
    (cellar::COMMANDS, cellar::CHECKS, cellar::UNITS),
    (setup::COMMANDS, setup::CHECKS, setup::UNITS),
    (serve::COMMANDS, serve::CHECKS, serve::UNITS),
    (tools::COMMANDS, tools::CHECKS, tools::UNITS),
    (
        transcripts::COMMANDS,
        transcripts::CHECKS,
        transcripts::UNITS,
    ),
];
#[test]
fn setup_accepts_the_declarations_without_owning_the_services() {
    use slop_core::api::boardwire::{AgentReply, AgentRequest, Operation};
    let paths = slop_core::api::paths::Paths::new(std::path::Path::new("/example")).unwrap();
    let checks: Vec<_> = MODULES.iter().map(|m| m.1).collect();
    let units: Vec<_> = MODULES.iter().map(|m| m.2).collect();
    assert!(setup::doctor(&paths, &checks).is_err());
    assert!(setup::units(&paths, &units).is_err());
    assert_eq!(policy::wrapped_command(&[]), policy::Decision::Deny);
    assert!(tools::run_action("disabled", &[]).is_err());
    let board: fn(&AgentRequest) -> Result<AgentReply, slop_core::api::Unavailable> =
        session::board;
    let request = AgentRequest {
        run: "sample".into(),
        environment: "".into(),
        operation: Operation::List,
    };
    for call in [board, serve::board] {
        assert!(call(&request).is_err())
    }
}
