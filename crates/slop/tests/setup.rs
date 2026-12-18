#[path = "install/binary.rs"]
mod binary;

use slop_core::api::{paths::Paths, release::Digest};
use slop_testkit::api::Sandbox;
use std::{fs, path::Path, process::Command};

fn run(managed_bot: bool, scenario: &str) -> Sandbox {
    let binary = env!("CARGO_BIN_EXE_slop");
    let sandbox = Sandbox::new(Path::new(binary)).unwrap();
    let output = Command::new("python3")
        .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap())
        .args(["-c", scenario])
        .arg(if managed_bot {
            binary::slop(&sandbox)
        } else {
            binary.into()
        })
        .arg(sandbox.home())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    sandbox
}

#[test]
fn adoption_only_writes_reviewed_config() {
    run(
        false,
        r#"
import os, pty, subprocess, sys, tomllib
from pathlib import Path
def exercise(home):
    old = home/'.config/slopmeister'
    cfg = home/'.config/slop'
    vault = home/'.slopmeister/vault'
    sessions = home/'.slopmeister/sessions'
    history = home/'.vault-git/obsidian.git'
    for folder in (old, vault, sessions, history/'objects', history/'refs'):
        folder.mkdir(parents=True)
    (history/'HEAD').write_text('ref: refs/heads/main\n')
    (vault/'notes.md').write_text('keep me')
    (old/'hosts.json').write_text('{"agent_hosts":{"hosts":{"sample":{}}},"board":{"hosts":{"relay":{}}}}')
    mode = old/'board.json'
    mode.write_text('{"mode":"remote"}')
    mode.chmod(0o600)
    host = old/'host'
    host.write_text('other')
    def snapshot(root):
        return {p:(p.stat().st_mode, p.read_bytes() if p.is_file() else None)
                for p in root.rglob('*') if root == cfg or (cfg != p and cfg not in p.parents)}
    def adopt(*args, answer=None, error=None):
        master, slave = pty.openpty()
        try:
            if answer is not None:
                os.write(master, answer + b'\n')
            res = subprocess.run([sys.argv[1],'onboard','--adopt-existing',*args],
                env={'HOME':str(home)}, cwd=home, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                stdin=slave if answer is not None else subprocess.DEVNULL, timeout=10)
        finally:
            os.close(master)
            os.close(slave)
        if error:
            assert res.returncode and error in res.stderr, res
        else:
            assert res.returncode == 0 and b'slop install --diff' in res.stdout, res
        if answer is not None:
            assert b'sample' in res.stderr and str(vault).encode() in res.stderr, res
    os.chmod(old/'hosts.json',0o600)
    host.chmod(0o600)
    adopt('--headless', error=b'unknown')
    host.write_text('sample\n')
    adopt('--headless','--step','install',error=b'--step')
    adopt('--headless','--bot','Example','shop',error=b'--bot')
    adopt(error=b'--headless')
    sessions.rmdir()
    adopt('--headless',error=b'sessions')
    sessions.mkdir()
    (old/'hosts.json').rename(old/'missing')
    adopt('--headless',error=b'incomplete board')
    (old/'missing').rename(old/'hosts.json')
    before = snapshot(home)
    adopt(answer=b'',error=b'declined')
    assert not cfg.exists() and snapshot(home) == before
    for args, answer in [(('--headless',),None),((),b'yes')]:
        adopt(*args,answer=answer)
        saved = snapshot(cfg)
        assert snapshot(home) == before and not (home/'dist').exists()
        assert (cfg/'host').read_text().strip() == 'sample'
        assert (cfg/'board.json').read_bytes() == mode.read_bytes()
        assert (cfg/'hosts.json').read_bytes() == (old/'hosts.json').read_bytes()
        assert tomllib.loads((cfg/'config.toml').read_text())['paths'] == dict(
            cellar=str(vault),cellar_git=str(history),sessions=str(sessions))
        assert all(mode & 0o077 == 0 for mode,_ in saved.values())
        adopt('--headless')
        assert snapshot(cfg) == saved and snapshot(home) == before
        for file in saved:
            file.unlink()
        cfg.rmdir()
    cfg.mkdir()
    original = '# keep\n[features]\ncore=true\n'
    config = cfg/'config.toml'
    config.write_text(original)
    config.chmod(0o600)
    config.write_text('[paths]\ncellar="/elsewhere"')
    adopt('--headless',error=b'conflicting paths.cellar')
    assert list(cfg.iterdir()) == [config]
    config.write_text(original)
    adopt('--headless')
    assert config.read_text().startswith(original)
    cfg.rename(home/'saved')
    cfg.symlink_to(sessions)
    adopt('--headless',error=b'unsafe')
    assert not list(sessions.iterdir())
exercise(Path(sys.argv[2]).resolve())
"#,
    );
}

#[test]
fn private_render_install_and_launch_share_overlay_inputs() {
    let sandbox = run(
        true,
        r#"
from pathlib import Path
import subprocess, shutil, sys
def exercise(root):
    home, stage = root/'home', root/'stage'
    stage.mkdir(mode=0o700)
    cfg = home/'.config/slop'
    cfg.mkdir(parents=True)
    (cfg/'host').write_text('sample')
    (cfg/'host').chmod(0o600)
    overlay = cfg/'overlay'
    overlay.mkdir(mode=0o700)
    manifest = overlay/'slop/bots.toml'
    manifest.parent.mkdir()
    manifest.write_text("""version = 1
global = "rules.md"
shared = "common.md"
[[bots]]
name = "Example"
host = "sample"
role = "plot"
plots = ["slopmeister"]
skills = ["sample"]
tool = "codex"
model = "default"
job = "job.md"
""")
    (overlay/'rules.md').write_text('Private {{TOOL}}')
    (overlay/'common.md').write_text('Shared')
    (overlay/'job.md').write_text('Private job')
    skill = overlay/'skills/sample/SKILL.md'
    skill.parent.mkdir(parents=True)
    skill.write_text('---\nname: sample\ndescription: sample\n---\nPrivate skill')
    target = overlay/'plots/slopmeister/target.md'
    target.parent.mkdir(parents=True)
    target.write_text('Private plot')
    policy = overlay/'permissions.toml'
    policy.write_text(Path('src/permissions.toml').read_text().replace('"glab auth", "glab config"','"glab auth", "glab config", "fixture blocked"'))
    policy.chmod(0o600)
    shutil.copytree('assets/plots',stage/'plots')
    shutil.copytree('assets/home',stage/'plots/home')
    shutil.copytree('assets/skills',stage/'src/skills')
    (stage/'src/claude').mkdir()
    for name in ('src/permissions.toml','src/claude/settings.json'):
        shutil.copyfile(name,stage/name)
    bot = home/'.orca/bots/Example'
    bot.mkdir(parents=True)
    (bot/'bot.json').write_text('{}')
    def cli(*args, error=None):
        p = subprocess.run([sys.argv[1],*args],cwd=stage,env={'HOME':str(home)},capture_output=True,timeout=20)
        assert (p.returncode and error in p.stderr) if error else p.returncode == 0, p
    dist = stage/'dist'
    for linked in (False,True):
        if linked:
            overlay.rename(root/'checkout')
            overlay.symlink_to(root/'checkout')
            manifest.rename(overlay/'bots.toml')
        overlay.chmod(0o770)
        cli('render',error=b'unsafe overlay root')
        cli('install','--diff',error=b'unsafe overlay root')
        overlay.chmod(0o700)
        cli('render')
        cli('render','--check')
        assert (dist/'codex/AGENTS.md').read_text() == 'Private Codex'
        assert (dist/'orca/bots/Example/SOUL.md').read_text() == 'Private job\nShared'
        assert 'Private plot' in (dist/'codex/plots/slopmeister.md').read_text()
        assert 'Private skill' in (dist/'codex/skills/sample/SKILL.md').read_text()
        rules = 'codex/rules/permissions.rules'
        assert '"fixture", "blocked"' in (dist/rules).read_text()
        cli('install','--diff')
        cli('install')
        assert (home/'.codex/AGENTS.md').read_bytes() == (dist/'codex/AGENTS.md').read_bytes()
        # Home gets every denial and just the lookup grants. Sessions get the full policy.
        installed = (home/'.codex/rules/permissions.rules').read_bytes().splitlines()
        denials = [line for line in (dist/rules).read_bytes().splitlines()
                   if b'], decision="forbidden",' in line]
        assert any(b'"fixture", "blocked"' in line for line in denials)
        assert [line for line in installed if line not in denials] == [
            line for line in (dist/rules).read_bytes().splitlines()
            if line.startswith((b'prefix_rule(pattern=["slop", "action",',
                                b'prefix_rule(pattern=["az",',
                                b'prefix_rule(pattern=["op", "run"]'))
            and b'], decision="allow",' in line]
        assert [line for line in installed if line in denials] == denials
        assert (bot/'SOUL.md').read_bytes() == (dist/'orca/bots/Example/SOUL.md').read_bytes()
        assert (bot/'skills/sample').resolve() == skill.parent.resolve()
        assert (stage/'src/permissions.toml').read_bytes() == Path('src/permissions.toml').read_bytes()
    dist.rename(root/'rendered')
    manifest.write_text('duplicate')
    cli('render',error=b'two bot manifests')
    cli('install','--diff',error=b'two bot manifests')
    (stage/'.git').mkdir()
    cli('render')
    cli('render','--check')
    assert b'Private Codex' not in (dist/'codex/AGENTS.md').read_bytes()
    assert not (dist/'codex/skills/sample').exists()
    manifest.unlink()
exercise(Path(sys.argv[2]).resolve())
"#,
    );
    let root = sandbox.home().canonicalize().unwrap();
    let paths = Paths::new(&root.join("home")).unwrap();
    let release = Digest::try_from("2".repeat(64)).unwrap();
    let launched = slop_setup::api::workspace_tree(&paths, &release).unwrap();
    for file in [
        "codex/AGENTS.md",
        "codex/plots/slopmeister.md",
        "codex/skills/sample/SKILL.md",
        "codex/rules/permissions.rules",
        "orca/bots/Example/SOUL.md",
    ] {
        assert_eq!(
            fs::read(launched.join(file)).unwrap(),
            fs::read(root.join("rendered").join(file)).unwrap(),
            "{file}"
        );
    }
}

#[test]
fn configured_remote_board_never_posts_locally() {
    run(
        false,
        r#"
import json, os, socketserver, subprocess, sys, threading
from pathlib import Path
calls = []
class Board(socketserver.StreamRequestHandler):
    def handle(self):
        calls.append(json.loads(self.rfile.readline())['op'])
        self.wfile.write(b'{"questions":[]}\n')
def exercise(home):
    cfg = home/'.config/slop'
    legacy = home/'.config/slopmeister'
    sock = home/'slopmeister/board/agent.sock'
    os.umask(0o077)
    for folder in (cfg, legacy, sock.parent):
        folder.mkdir(parents=True)
    (legacy/'board.json').write_text('{"mode":"local"}')
    def cli(action,*args):
        p = subprocess.run([sys.argv[1],'board',action,'--run','run_abcdef',*args],
            env={'HOME':str(home),'XDG_STATE_HOME':str(home)},input=b'{"title":"Test"}',
            timeout=10,capture_output=True)
        return p.stderr.decode() if p.returncode else json.loads(p.stdout)
    with socketserver.UnixStreamServer(str(sock),Board) as server:
        threading.Thread(target=server.serve_forever,daemon=True).start()
        assert cli('list') == {'questions':[]}
        (legacy/'board.json').write_text('{"mode":"remote"}')
        assert 'slop onboard --adopt-existing' in cli('list')
        (legacy/'host').write_text('sample')
        (legacy/'hosts.json').write_text('{"board":{"hosts":{"relay":{}}}}')
        assert 'slop onboard --adopt-existing' in cli('post')
        assert cli('list','--board','local') == {'questions':[]}
        (legacy/'board.json').unlink()
        assert 'slop onboard --adopt-existing' in cli('list')
        mode = cfg/'board.json'
        mode.write_text('{"mode":"local"}')
        assert cli('list') == {'questions':[]}
        (legacy/'board.json').write_text('{"mode":"local"}')
        mode.write_text('{"mode":"remote"}')
        assert 'no remote board configured' in cli('list')
        assert cli('list','--board','local') == {'questions':[]}
        mode.unlink()
        (cfg/'hosts.json').write_text('{"board":{"hosts":{"relay":{}}}}')
        assert 'invalid board settings' in cli('list')
        (cfg/'host').write_text('sample')
        assert 'board unavailable' in cli('list')
        endpoint = home/'unreachable.json'
        endpoint.write_text(json.dumps({'agent_socket':str(home/'absent.sock')}))
        assert 'board unreachable' in cli('post','--config',str(endpoint))
        mode.write_text('{"mode":"bogus"}')
        assert 'invalid board settings' in cli('list')
        assert calls == ['list'] * 4, calls
exercise(Path(sys.argv[2]).resolve())
"#,
    );
}
