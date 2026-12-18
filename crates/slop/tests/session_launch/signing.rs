#[test]
fn test_path_conditional_identity_and_signing_survive_operator_commit() {
    super::run_session(
        r###"
    world.state.mkdir()
    name = 'slopmeister-signed'
    ws = repo / '.worktrees' / name
    config = home / '.config/slop'
    plot = config / 'overlay/plots/slopmeister/plot.toml'
    plot.parent.mkdir(parents=True)
    (config / "overlay").chmod(0o700)
    declaration = Path('assets/plots/slopmeister/plot.toml').read_text()
    plot.write_text(declaration.replace('commit = "allow"', 'commit = "deny"'))
    profile = config / 'spine.toml'
    profile.write_text('''[plot.slopmeister]
profile = "default"
gate = {command = ["test", "-f", "application.txt"], timeout_s = 10}
[profile.default.end_reviewer]
enabled = false
''')
    profile.chmod(0o600)
    pinned = '#!/bin/sh\nexec "$TEST_SLOP" "$@"\n'
    data = home / '.local/share/slop'
    release = Path('releases') / hashlib.sha256(pinned.encode()).hexdigest()
    executable(data / release / 'slop', pinned).chmod(0o755)
    (data / 'current').symlink_to(release)
    env = {k:v for k,v in world.env.items() if not k.startswith(('GIT_AUTHOR_', 'GIT_COMMITTER_'))}
    del env['GIT_CEILING_DIRECTORIES'], env['PLOT_SESSION_NO_LAUNCH']
    env.update(TEST_SLOP=sys.argv[1], TEST_WS=str(ws), TEST_TOOL='codex', LANG='C')

    def git(path, *args):
        return subprocess.run(['git', *args], cwd=path, env=env, check=True,
                              stdout=subprocess.PIPE, text=True, timeout=15).stdout.strip()

    def slop(path, *args):
        p = subprocess.run([sys.argv[1], '--json', *args], env=env, cwd=path,
                           input='Mode: freeform\n\nCheck it.', capture_output=True, text=True, timeout=35)
        assert p.returncode == 0, (args, p.stdout, p.stderr)
        return json.loads(p.stdout)['result']

    def doctor(path, signing):
        report = subprocess.run([sys.argv[1], 'doctor'], cwd=path, env=env, text=True,
                                capture_output=True, check=True, timeout=60).stdout
        assert 'git:identity: ok' in report.splitlines()
        rows = [line.split(',')[0] for line in report.splitlines() if line.startswith('git:signing:')]
        assert rows == [f'git:signing: {signing}'], rows
        assert email not in report and 'global@example.invalid' not in report
        assert str(root / 'public') not in report and str(root / 'global') not in report

    def check_commit(path, name, address):
        git(path, 'verify-commit', 'HEAD')
        actual = git(path, 'show', '-s', '--format=%an %ae %cn %ce %GS', 'HEAD')
        assert actual == f'{name} {address} {name} {address} {address}', actual

    remote = root / 'origin.git'
    git(repo, 'clone', '--bare', '.', remote)
    git(repo, 'remote', 'add', 'origin', remote)
    outside = target(root / 'outside')
    git(outside, 'clone', '--bare', '.', root / 'outside.git')
    git(outside, 'remote', 'add', 'origin', root / 'outside.git')
    email = 'public@users.noreply.github.com'
    allowed = root / 'allowed'
    with allowed.open('w') as signers:
        for label, address in [('global', 'global@example.invalid'), ('public', email)]:
            key = root / label
            subprocess.run(['ssh-keygen', '-q', '-t', 'ed25519', '-N', '', '-f', key],
                           env=env, check=True, timeout=10)
            signers.write(f'{address} ' + key.with_suffix('.pub').read_text())

    env['XDG_CONFIG_HOME'] = str(home / '.config')
    files = {
        home / '.gitconfig': '[user]\nname = Home\n',
        config.parent / 'git/config': '[user]\nname = XDG\n',
        Path(env['GIT_CONFIG_GLOBAL']): f'''[user]
    name = Global
    email = global@example.invalid
    signingkey = {root}/global
[gpg]
    format = ssh
[gpg "ssh"]
    allowedSignersFile = {allowed}
[commit]
    gpgsign = true
[includeIf "gitdir:{repo}/"]
    path = {root}/conditional
''',
        root / 'conditional': f'''[user]
    name = Public
    email = {email}
    signingkey = {root}/public
''',
    }
    for path, content in files.items():
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(content)

    def check_configs():
        for path, content in files.items():
            assert path.read_bytes() == content.encode(), path

    executable(home / '.local/bin/codex', '''#!/usr/bin/env python3
from pathlib import Path
import os
assert not any(k.startswith(('GIT_AUTHOR_', 'GIT_COMMITTER_')) for k in os.environ)
assert Path.cwd() == Path(os.environ['TEST_WS'])
with (Path.home() / 'starts').open('a') as starts:
    print(Path.cwd(), file=starts)
''')
    launch_args = ['launch', str(repo), 'slopmeister', name, '--tool', 'codex',
                   '--model', 'fixture-model', '--confirm-timeout', '2']
    assert slop(home, *launch_args, '--repository', str(outside))['confirmed']
    check_configs()
    assert slop(home, *launch_args, '--redispatch')['confirmed']
    assert (home / 'starts').read_text().splitlines() == [str(ws), str(ws)]
    check_configs()

    # The companion sits inside the matched tree but has its own Git directory.
    companion = ws / '.slopmeister-repos' / outside.name
    (companion / 'application.txt').write_text('companion')
    git(companion, 'add', 'application.txt')
    slop(companion, 'candidate', 'freeze')
    slop(companion, 'spine', 'gate')
    git(companion, 'commit', '-m', 'Global checkpoint')
    check_commit(companion, 'Global', 'global@example.invalid')
    state = Path(git(ws, 'rev-parse', '--absolute-git-dir')) / 'slopmeister-config/state.json'
    original = state.read_bytes()
    assert json.loads(original)['commit'] == 'deny'
    change = ws / 'application.txt'
    change.write_text('signed\n')
    git(ws, 'add', change.name)
    slop(ws, 'candidate', 'freeze')
    git(ws, 'commit', '-m', 'Signed checkpoint')
    check_commit(ws, 'Public', email)
    head = git(ws, 'rev-parse', 'HEAD')
    slop(ws, 'candidate', 'verify-commit', '--commit', head)
    slop(ws, 'candidate', 'freeze')
    slop(ws, 'spine', 'gate')
    refused = subprocess.run([sys.argv[1], '--json', 'deliver', '--push-only'], cwd=ws,
                             env=dict(env, GIT_AUTHOR_NAME='Override'), text=True,
                             capture_output=True, timeout=15)
    assert refused.returncode and 'Git context override' in json.loads(refused.stdout)['error']
    assert slop(ws, 'deliver', '--push-only')['pushed']
    assert git(remote, 'rev-parse', name) == head
    git(remote, 'verify-commit', name)
    check_configs()

    doctor(ws, 'ok')
    change.write_text('signer missing\n')
    git(ws, 'add', change.name)
    staged = git(ws, 'write-tree')
    (root / 'public').unlink()
    doctor(ws, 'problem')
    doctor(companion, 'ok')
    failed = subprocess.run(['git', 'commit', '-m', 'Unsigned checkpoint'], cwd=ws, env=env,
                            capture_output=True, text=True, timeout=15)
    assert failed.returncode and 'No private key found' in failed.stderr, failed.stderr
    assert git(ws, 'rev-parse', 'HEAD') == head
    assert git(ws, 'write-tree') == staged
    assert state.read_bytes() == original
    check_configs()
"###,
    );
}
