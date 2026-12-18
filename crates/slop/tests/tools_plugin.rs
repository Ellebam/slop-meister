use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::process::Command;

#[test]
fn sync_only_updates_known_enabled_hooks_at_the_checked_version() {
    let sandbox =
        slop_testkit::api::Sandbox::new(std::path::Path::new(env!("CARGO_BIN_EXE_slop"))).unwrap();
    let home = sandbox.home();
    let root = home.join(".codex");
    let bin = home.join(".local/bin/codex");
    fs::create_dir_all(bin.parent().unwrap()).unwrap();
    fs::create_dir(&root).unwrap();
    fs::write(
        root.join("config.toml"),
        r#"
[hooks.state."demo@local:Stop:0:0"]
trusted_hash = "sha256:old"
[hooks.state."demo@local:Start:0:0"]
enabled = false
"#,
    )
    .unwrap();
    fs::write(
        &bin,
        r#"#!/usr/bin/env node
const lines = require('node:readline').createInterface({input: process.stdin})
const home = process.env.HOME
lines.on('line', line => {
  const {id, method, params} = JSON.parse(line)
  let result
  if (method === 'hooks/list') {
    if (process.env.CODEX_HOME === home+'/.codex') process.exit(2)
    const hooks = [['demo@local','Stop'], ['demo@local','Start'], ['other@local','Stop']]
      .map(([pluginId,eventName]) => ({pluginId,eventName,key:[pluginId,eventName,1,0].join(':'),
        source:'plugin',enabled:true,trustStatus:'modified',currentHash:'sha256:a/sha256:b'}))
    result = {data:[{hooks}]}
  } else if (method === 'config/read') {
    result = {layers:[{name:{type:'user'},version:'test-version'}]}
  } else if (method === 'config/batchWrite') {
    if (process.env.CODEX_HOME !== home+'/.codex') process.exit(2)
    require('node:fs').writeFileSync(home+'/written', JSON.stringify(params))
    result = {status:'ok'}
  } else return
  console.log(JSON.stringify({id,result}))
})
"#,
    )
    .unwrap();
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o700)).unwrap();
    let written = home.join("written");
    for action in ["check", "sync"] {
        let out = Command::new(env!("CARGO_BIN_EXE_slop"))
            .args(["codex-plugin", action])
            .env("HOME", home)
            .env_remove("CODEX_HOME")
            .env_remove("ORCA_USER_DATA_PATH")
            .env_remove("XDG_CONFIG_HOME")
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(1),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        if action == "check" {
            assert!(!written.exists())
        }
    }
    let value: serde_json::Value = serde_json::from_slice(&fs::read(written).unwrap()).unwrap();
    assert_eq!(value["expectedVersion"], "test-version");
    let edits = value["edits"].as_array().unwrap();
    assert_eq!(edits.len(), 2);
    assert!(edits.iter().all(|edit| {
        edit["keyPath"]
            .as_str()
            .unwrap()
            .contains("demo@local:Stop:1:0")
    }));
}
