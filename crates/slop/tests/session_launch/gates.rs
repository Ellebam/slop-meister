#[test]
fn gate_and_proof_delivery() {
    super::run_session(&format!("    high = True\n{DELIVERY}"));
}

#[test]
fn gate_and_proof_delivery_with_optional_tester() {
    super::run_session(&format!("    high = False\n{DELIVERY}"));
}

const DELIVERY: &str = r###"
    world.state.mkdir()
    data = home / '.local/share/slop'
    pinned = '#!/bin/sh\nexec "$TEST_SLOP" "$@"\n'
    release = Path('releases') / hashlib.sha256(pinned.encode()).hexdigest()
    executable(data / release / 'slop', pinned)
    (data / 'current').symlink_to(release)
    env = {k:v for k,v in world.env.items() if not k.startswith('GIT_') and k!='PLOT_SESSION_NO_LAUNCH'}
    env.update(TEST_SLOP=sys.argv[1], TEST_TOOL='codex', TEST_GROUP='1')
    def slop(path, *args, error=None):
        p = subprocess.run([sys.argv[1], '--json', *args], env=env, cwd=path,
                           input='Mode: spine\n\nCheck it.', capture_output=True, text=True, timeout=40)
        assert p.stdout, (args,p.stderr)
        reply = json.loads(p.stdout)
        if error:
            assert p.returncode and error in reply['error'], (args,reply)
            return reply['error']
        assert p.returncode == 0 and reply['ok'], (args,reply,p.stderr)
        return reply['result']

    launch_args = ['launch',str(repo),'slopmeister',name,'--tool','codex','--model','fixture-model','--confirm-timeout','3']
    overlay = home/'.config/slop/overlay'
    plot = overlay/'plots/custom/plot.toml'
    from shutil import copytree
    copytree('assets/plots/slopmeister',plot.parent)
    overlay.chmod(0o700)
    plot.write_text(Path('assets/plots/slopmeister/plot.toml').read_text().replace('commit = "allow"','commit = "deny"'))
    slop(home,'launch',str(repo),'custom','custom-worker','--tool','codex','--preflight',error='[plot.custom.gate]')
    for extra in (['--preflight'], []):
        message = slop(home,*launch_args,'--set','stability=high',*extra,error='[plot.slopmeister.mutation]')
        assert 'spine.toml' in message and 'timeout_s' in message and 'command' in message and not ws.exists()
    assert slop(home,*launch_args,'--preflight')['gate']=='standard'
    assert slop(home,'launch',str(repo),'example-notes','example-notes-read','--tool','codex',
                '--set','stability=high','--preflight')['preflight']

    from tests.support.repos import git
    second = target(root/'second')
    for checkout in (repo,second):
        remote = root/(checkout.name+'.git')
        git(checkout,'clone','-q','--bare','.',str(remote))
        git(checkout,'remote','add','origin',str(remote))
    config = home/'.config/slop/spine.toml'
    config.parent.mkdir(parents=True,exist_ok=True)
    hook = 'mutation' if high else 'gate'
    config.write_text(f'[plot.slopmeister.{hook}]\ncommand=["test","-s","change"]\ntimeout_s=10\n')
    config.chmod(0o600)
    stability = 'high' if high else 'normal'
    slop(home,*launch_args,'--set','stability='+stability,'--repository',str(second))
    companion = ws/'.slopmeister-repos/second'
    def freeze(member,text):
        (member/'change').write_text(text)
        git(member,'add','change')
        git(member,'commit','-qm','Apply change')
        return slop(member,'candidate','freeze')['id']
    freeze(ws,'')
    failed = slop(ws,'spine','gate',error='failed gate record')
    assert 'exit 1' in failed and 'slop spine explain' in failed, failed
    first = freeze(ws,'one')
    other = freeze(companion,'broken' if high else 'two')
    assert slop(ws,'spine','gate','--cwd',str(ws))['depth']==('mutation' if high else 'standard')
    child = repo/'.worktrees/slopmeister-proof'
    (world.state/'live').unlink()
    env.update(TEST_OWNER=str(ws),TEST_WS=str(child))
    proof = slop(home,'launch',str(repo),'slopmeister',child.name,'--tool','codex','--model',
                 'fixture-model','--proof-for',name,'--confirm-timeout','3')
    assert proof['proof_run']=='run_proof', proof
    evidence = root/'evidence'
    evidence.write_text('Checked the frozen change')
    evidence.chmod(0o600)
    def send(candidate, verdict='pass', kind='tester', error=None):
        return slop(child,'spine','receipt',kind,'--candidate',candidate,'--verdict',verdict,
                    '--evidence-file',str(evidence),error=error)
    pickup = ['spine','receipt','tester','--run','run_proof']
    env['ORCA_TERMINAL_HANDLE']='term_fixture'
    send(first,error='proof terminal')
    env['ORCA_TERMINAL_HANDLE']='term_proof'
    run_file = world.state/(child.name+'.run')
    run = run_file.read_bytes()
    run_file.write_text('run_abcdef12')
    send(first,error='unconfirmed-run')
    run_file.write_bytes(run)
    assert slop(ws,'spine','explain')['proof_runs']==['run_proof']
    send('0'*64,error='candidate')
    send(first,kind='gate',error='tester or recheck')
    evidence.chmod(0o644)
    send(first,error='private evidence')
    evidence.chmod(0o600)
    assert send(first)['next']=='slop spine receipt tester --run run_proof'
    slop(ws,*pickup[:-1],'run_abcdef12',error='foreign proof')
    slop(ws,'spine','receipt','recheck','--run','run_proof',error='proof-run_proof-recheck.json')
    assert slop(ws,*pickup)['candidate']==first
    send(first,'fail')
    slop(ws,*pickup,error='failed tester')
    send(first)
    slop(ws,*pickup)
    send(other,'fail')
    slop(companion,*pickup,error='failed tester')
    if high:
        other = freeze(companion,'two')
        send(other)
        assert slop(companion,*pickup)['candidate']==other

    executable(root/'bin/codex', '''#!/usr/bin/env python3
from pathlib import Path
import sys
prompt = sys.stdin.read()
other = Path(sys.argv[sys.argv.index('--add-dir')+1])
assert str(other) in prompt and (other/'change').read_text() in ('two','changed')
assert Path('change').read_text() in ('one','fixed') and not (other/'AGENTS.md').exists()
with (Path.home()/'reviews').open('a') as calls:
    print('combined',file=calls)
print('{"model":"gpt-6.2-sol","effort":"high","passed":true}')
''')
    review = ['review','run','--mode','diff','--guide',str(evidence),'--prompt','Check both trees']
    verdict = slop(ws,*review,'--candidate',first)
    assert [row['candidate'] for row in verdict['members']]==[first,other]
    assert slop(ws,*review)==verdict and (home/'reviews').read_text().splitlines()==['combined']
    status = ['review','replace','--mode','diff','--status']
    assert slop(ws,*status)['current']
    slop(companion,*review,error='primary')
    check = ['deliver','--check']
    push = ['deliver','--push-only']
    slop(ws,*check,'--push-only',error='--check')
    assert 'second' in slop(ws,*push,error='gate.json')
    slop(companion,'spine','gate')
    if not high:
        slop(ws,*check,error='failed tester')
        slop(companion,*push,error='failed tester')
        sys.exit(0)
    slop(ws,*check,error='recheck')
    send(other,kind='recheck')
    slop(companion,'spine','receipt','recheck','--run','run_proof')
    send(first,'fail')
    slop(companion,*check,error='proof changed')
    send(first)
    slop(ws,*pickup)
    (companion/'change').write_text('drift')
    slop(ws,*push,error='changed')
    (companion/'change').write_text('two')
    remote = git(companion,'remote','get-url','origin').strip()
    git(companion,'remote','set-url','origin',str(root/'wrong'))
    slop(ws,*push,error='origin differs')
    git(companion,'remote','set-url','origin',remote)
    for member in (ws,companion):
        assert slop(member,*check)['ready']
        assert not git(member,'ls-remote','origin','refs/heads/'+name).strip()
        assert slop(member,*push)['pushed']
    other = freeze(companion,'changed')
    assert not slop(ws,*status)['current']
    slop(ws,*review,error='members changed')
    slop(ws,*push,error='members changed')
    slop(companion,'spine','gate')
    send(other)
    slop(companion,*pickup)
    send(other,kind='recheck')
    slop(companion,'spine','receipt','recheck','--run','run_proof')
    fixed = freeze(ws,'fixed')
    slop(ws,'spine','gate')
    send(first,error='candidate')
    slop(ws,'review','replace','--mode','diff')
    slop(ws,*review)
    send(fixed)
    slop(ws,*pickup)
    slop(companion,*check,error='recheck')
    send(fixed,kind='recheck')
    slop(ws,'spine','receipt','recheck','--run','run_proof')
    assert slop(companion,*check)['ready']
    third = target(root/'third')
    git(third,'clone','-q','--bare','.',str(root/'third.git'))
    git(third,'remote','add','origin',str(root/'third.git'))
    slop(ws,'workspace','repository','add','--workspace',str(ws),'--repo',str(third))
    freeze(ws/'.slopmeister-repos/third','three')
    assert not slop(ws,*status)['current']
    slop(ws,*review,error='members changed')
    slop(companion,*push,error='members changed')
"###;
