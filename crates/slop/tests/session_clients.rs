use std::process::Command;

#[test]
fn opencode_start_routes_only_selected_references_and_preserves_args() {
    let output=Command::new("python3").arg("-B").arg("-c").arg(r###"
from pathlib import Path
import tempfile,subprocess,sys,json,os
with tempfile.TemporaryDirectory(dir='/tmp') as tmp:
    home=Path(tmp).resolve()
    tools=home/'.local/bin'
    tools.mkdir(parents=True)
    env=dict(PATH=str(tools)+':/usr/bin:/bin',HOME=str(home),UNRELATED='op://example/item/unrelated')
    client=tools/'opencode'
    client.write_text('''#!/bin/sh
set -eu
test "$UNRELATED" = "op://example/item/unrelated"
test -z "${SLOPMEISTER_OP_RUN-}"
test -z "${SLOPMEISTER_OPENCODE_REFERENCES-}"
test "$1" = --prompt
test "$2" = "a b"
test "${PROVIDER-}" = fixture
echo started
''')
    client.chmod(0o700)
    wrapper=tools/'op'
    wrapper.write_text('''#!/bin/sh
set -eu
test "$1" = run && test "$2" = --
test "$SLOPMEISTER_SECRET_BROKER" = 1
test "$PROVIDER" = op://example/item/provider
test -z "${UNRELATED-}"
test -z "${EXTRA-}"
shift 2
export PROVIDER=fixture SLOPMEISTER_OP_RUN=1
touch "$HOME/wrapper"
exec "$@"
''')
    wrapper.chmod(0o700)
    config=home/'.config/opencode/opencode.jsonc'
    config.parent.mkdir(parents=True)
    config.write_text('// {env:MISS}\n{"apiKey":"{env:PROVIDER}"}')
    refs=home/'.config/slopmeister/opencode.env'
    def run():
        return subprocess.run([sys.argv[1],'opencode','start','--',str(client),'--prompt','a b'],cwd=home,env=env,capture_output=True,timeout=10)
    p=run()
    assert p.returncode!=0 and not (home/'wrapper').exists()
    refs.parent.mkdir(parents=True)
    refs.write_text('PROVIDER=op://example/item/provider\nEXTRA=op://example/item/extra\n')
    refs.chmod(0o600)
    p=run()
    assert p.returncode==0 and p.stdout==b'started\n' and not p.stderr and (home/'wrapper').is_file(),p.returncode
    (home/'wrapper').unlink()
    env['PROVIDER']='fixture'
    p=run()
    assert p.returncode==0 and not (home/'wrapper').exists()
"###).arg(env!("CARGO_BIN_EXE_slop")).env_clear().env("PATH",std::env::var_os("PATH").unwrap()).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn dispatcher_prepares_a_private_standing_session_without_starting_a_worker() {
    let result=Command::new("python3").arg("-B").arg("-c").arg(r###"
from pathlib import Path
import tempfile,subprocess,sys,json,os,tomllib
with tempfile.TemporaryDirectory(dir='/tmp') as tmp:
    home=Path(tmp).resolve()
    tools=home/'.local/bin'
    tools.mkdir(parents=True)
    env=dict(PATH=str(tools)+':/usr/bin:/bin',HOME=str(home),DISPATCH_NO_LAUNCH='1',DISPATCH_STATE_DIR=str(home/'records'))
    for tool in ('claude','codex'):
        (tools/tool).symlink_to('/usr/bin/true')
    import hashlib
    digest=hashlib.sha256(b'pinned').hexdigest()
    data=home/'.local/share/slop'
    binary=data/'releases'/digest/'slop'
    binary.parent.mkdir(parents=True)
    binary.write_bytes(b'pinned')
    binary.chmod(0o755)
    (data/'current').symlink_to('releases/'+digest)
    host=home/'.config/slop/host'
    host.parent.mkdir(parents=True)
    host.write_text('guest')
    host.chmod(0o600)
    def run(*args):
        p=subprocess.run([sys.argv[1],'--json',*args],cwd=home,env=env,capture_output=True,text=True,timeout=20)
        assert p.stdout and not p.stderr,(p.returncode,p.stderr)
        return json.loads(p.stdout)
    result=run('dispatch','codex','--host-name','--model','fixture')
    assert result['ok'],result
    row=result['result']
    ws=Path(row['workspace'])
    assert ws.name.startswith('dispatcher-guest-codex-codex-') and row['skipped']
    state=json.loads((ws/'.slopmeister-config/state.json').read_text())
    assert state['run']=='dispatcher' and state['release']==digest and not state['unattended']
    assert run('workspace','check',str(ws))['ok']
    kickoff=Path(row['kickoff'])
    assert kickoff.stat().st_mode&0o777==0o600 and kickoff.read_text().startswith('slopmeister-dispatcher=guest-codex role=standing')
    assert '--model fixture' in row['command'] and 'approval_policy=' in row['command']
    assert tomllib.loads((home/'.codex/config.toml').read_text())['projects'][str(ws)]['trust_level']=='trusted'
    for flags in [('agy',),('codex','--open'),('codex','../bad'),('codex','name','--host-name')]:
        assert not run('dispatch',*flags)['ok']
    assert len(list(ws.parent.iterdir()))==1
    other=run('dispatch','claude','worker')
    assert other['ok'],other
    assert '--permission-mode auto' in other['result']['command']
    assert json.loads((home/'.claude.json').read_text())['projects'][other['result']['workspace']]['hasTrustDialogAccepted']
"###).arg(env!("CARGO_BIN_EXE_slop")).env_clear().env("PATH",std::env::var_os("PATH").unwrap()).output().unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
}
