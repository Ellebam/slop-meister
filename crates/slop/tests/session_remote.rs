use std::process::Command;

#[test]
fn dedicated_route_and_remote_role_required_before_slot_reads() {
    let output=Command::new("python3").arg("-B").arg("-c").arg(r###"
from pathlib import Path
import tempfile,subprocess,sys,json,os
with tempfile.TemporaryDirectory(dir='/tmp') as tmp:
    home=Path(tmp).resolve()
    ssh=home/'.ssh'
    ssh.mkdir(mode=0o700)
    config=ssh/'slopmeister-remote.conf'
    config.write_text('Host sample\n')
    config.chmod(0o600)
    helper=home/'ssh'
    helper.write_text('''#!/bin/sh
set -eu
test "$1" = -F
shift 2
while [ "$1" = -o ]; do shift 2; done
test "$#" = 3 && test "$1" = -- && test "$2" = sample && test "$3" = ".local/bin/slop remote-stdio" || exit 255
echo called >> "$HOME/calls"
export HOME="$TEST_REMOTE_HOME"
exec "$EXE" remote-stdio
''')
    helper.chmod(0o700)
    env=dict(PATH=str(home)+':'+os.environ['PATH'],HOME=str(home),TEST_REMOTE_HOME=str(home),EXE=sys.argv[1])
    local=home/'.config/slop'
    local.mkdir(mode=0o700,parents=True)
    for name,text in [('host','sample'),('hosts.json','{"agent_hosts":{"hosts":{"sample":{}}}}'),('config.toml','[features]\nslots=true\n')]:
        (local/name).write_text(text)
        (local/name).chmod(0o600)
    def run(*cmd):
        p=subprocess.run([sys.argv[1],'--json',*cmd,'--host','sample'],cwd=home,env=env,input=b'Mode: freeform\n\nCheck it.\n',capture_output=True,timeout=10)
        return json.loads(p.stdout)
    assert run('slot','status',str(home))['ok']
    dotfiles=home/'dotfiles'
    dotfiles.mkdir(mode=0o700)
    ssh.rename(home/'settings')
    (dotfiles/'ssh').symlink_to(home/'settings')
    ssh.symlink_to('dotfiles/ssh')
    linked=run('slot','status',str(home))
    assert linked['ok'],linked
    calls=(home/'calls').read_text()
    dotfiles.chmod(0o777)
    assert not run('slot','status',str(home))['ok']
    assert (home/'calls').read_text()==calls
    dotfiles.chmod(0o700)
    config.rename(home/'route')
    config.symlink_to('../route')
    (home/'route').chmod(0o666)
    assert not run('slot','status',str(home))['ok']
    assert (home/'calls').read_text()==calls
    (home/'route').chmod(0o600)
    config.write_text('Host sample\nHost *\n  AddressFamily inet\n  IdentitiesOnly yes\n')
    assert run('slot','status',str(home))['ok']
    calls=(home/'calls').read_text()
    for bad in ['Host *', 'Host *\nHost sample', 'Host sample\nHost s*',
                'Host sample\nHost *\nInclude extra', 'Host sample\nHost sample']:
        config.write_text(bad+'\n')
        assert not run('slot','status',str(home))['ok']
        assert (home/'calls').read_text()==calls
    config.write_text('Host sample\n')
    (local/'host').write_text('different')
    assert not run('slot','status',str(home))['ok']
    assert not run('claims','inspect','--workspace',str(home))['ok']
    calls=(home/'calls').read_text()
    assert len(calls.splitlines())==5
    (local/'host').write_text('sample')
    (local/'config.toml').write_text('[features]\norca=true\n')
    import hashlib
    digest=hashlib.sha256(b'pinned').hexdigest()
    data=home/'.local/share/slop'
    binary=data/'releases'/digest/'slop'
    binary.parent.mkdir(parents=True)
    binary.write_bytes(b'pinned')
    binary.chmod(0o755)
    (data/'current').symlink_to('releases/'+digest)
    # Each side of a launch holds its own node lock.
    sender=home/'sender'
    sender.mkdir(mode=0o700)
    (sender/'.ssh').mkdir(mode=0o700)
    route=sender/'.ssh/slopmeister-remote.conf'
    route.write_text(config.read_text())
    route.chmod(0o600)
    env['HOME']=str(sender)
    env['PATH']=str(home)+':/usr/bin:/bin'
    args=('launch','slopmeister','slopmeister-remote','--directory','--tool','codex','--preflight')
    refused=run(*args)
    assert not refused['ok'] and 'client tools' in refused['error'],refused
    clients=home/'.local/bin'
    clients.mkdir()
    (clients/'claude').symlink_to('/usr/bin/true')
    (clients/'codex').write_text('#!/bin/sh\nexit 0\n')
    assert not run(*args)['ok']
    (clients/'codex').chmod(0o700)
    ready=run(*args)
    assert ready['ok'] and ready['result']['release']==digest,ready
    assert ready['result']['worker']['tool']=='codex'
    ws=home/'.slop/sessions/slopmeister-remote'
    assert not ws.exists()
    ws.mkdir(parents=True)
    duplicate=run(*args[:-1])
    assert not duplicate['ok'] and 'existing workspace' in duplicate['error'],duplicate
    assert not list(ws.iterdir())
"###).arg(env!("CARGO_BIN_EXE_slop")).env_clear().env("PATH",std::env::var_os("PATH").unwrap()).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}
