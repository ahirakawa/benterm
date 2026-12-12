//! `benterm keys` prints the keys in effect and the commands they run.

mod common;

use benterm_ipc::cli::{self, CliEnv};
use benterm_ipc::{ListKeys, Request};
use common::start_server;

fn run(env: &CliEnv, args: &[&str]) -> (u8, String, String) {
    let args: Vec<String> = args.iter().map(|arg| arg.to_string()).collect();
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let code = cli::run(&args, env, std::io::empty(), &mut stdout, &mut stderr);
    (
        code,
        String::from_utf8(stdout).unwrap(),
        String::from_utf8(stderr).unwrap(),
    )
}

fn env(server: &common::TestServer) -> CliEnv {
    CliEnv {
        socket: Some(server.path.clone().into_os_string()),
        ..CliEnv::default()
    }
}

#[test]
fn keys_prints_each_key_with_its_command_and_where_it_works() {
    let server = start_server();
    let (code, stdout, stderr) = run(&env(&server), &["keys"]);
    assert_eq!((code, stderr.as_str()), (0, ""));
    assert_eq!(
        stdout,
        "cmd-d Pane: Split Right (PaneGrid)\n\
         cmd-k Command Palette: Toggle Command Palette\n"
    );
    assert_eq!(server.app.requests(), [Request::ListKeys(ListKeys {})]);
}

#[test]
fn keys_json_prints_an_object_on_a_line() {
    let server = start_server();
    let (code, stdout, _) = run(&env(&server), &["keys", "--json"]);
    assert_eq!(code, 0);
    let lines: Vec<serde_json::Value> = stdout
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0]["key"], "cmd-d");
    assert_eq!(lines[0]["command"], "Pane: Split Right");
    assert_eq!(lines[0]["context"], "PaneGrid");
    assert!(lines[1].get("context").is_none());
}

#[test]
fn keys_takes_no_argument() {
    let server = start_server();
    let (code, _, stderr) = run(&env(&server), &["keys", "extra"]);
    assert_eq!(code, 2);
    assert!(stderr.contains("extra"), "{stderr}");
}
