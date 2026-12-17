use std::{path::Path, process::Command};

#[path = "session_launch/signing.rs"]
mod signing;

fn run_session(scenario: &str) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let setup = r###"
from tests.integration.launch.helpers import machine,launch,target,executable
from pathlib import Path
import tempfile,hashlib,subprocess,sys,json,os
with tempfile.TemporaryDirectory(dir='/tmp') as tmp:
    root=Path(tmp).resolve()
    world=machine(root)
    repo=target(root/'repo')
    name='slopmeister-replay'
    ws=repo/'.worktrees'/name
    home=root/'home'
    fake=root/'bin/orca'
    executable(fake,'''#!/usr/bin/env python3
from pathlib import Path
import os,json,sys
ws=Path(os.environ['TEST_WS'])
base=Path(os.environ['PLOT_SESSION_STATE_DIR'])
key=' '.join(sys.argv[1:3])
with (base/'calls').open('a') as calls:
    print(key,file=calls)
session='00000000-0000-4000-8000-000000000001'
row={}
if key=='orchestration send':row={'messageId':'msg_test','requestId':'req_test'}
if key=='bot list': row={'bots':[{'name':'sample','id':'sample-id'}]}
if key=='bot chats':row={'bot':'sample','chats':[{'self':True,'id':'chat'}]}
if key.startswith('orchestration run-'):
    binding={'id':'run_fixture','objective':ws.name,'coordinator_handle':'term_fixture','legacy':0}
    row={'run':None if key.endswith('current') else binding}
if key=='repo list': row={'repos':[]}
if key=='terminal list': row={'truncated':False,'terminals':[]}
if key=='terminal list' and (base/'live').exists():
    row['terminals']=[{'handle':'term_fixture','worktreePath':str(ws)}]
if key=='terminal close':
    row={'close':{'handle':'term_fixture','ptyKilled':True}}
    (base/'live').unlink()
if key=='terminal create':
    row={'terminal':{'handle':'term_fixture'}}
    if 'TEST_TOOL' in os.environ:
        (base/'live').touch()
        import subprocess
        subprocess.run([base/(ws.name+'.command')],env=dict(os.environ,ORCA_TERMINAL_HANDLE='term_fixture'),check=True)
    f=Path(os.environ['CODEX_HOME'])/'sessions'/('rollout-'+session+'.jsonl')
    f.parent.mkdir(exist_ok=True)
    data=[{'type':'session_meta','payload':{'cwd':str(ws),'id':session}},
          {'type':'turn_context','payload':{'model':os.getenv('TEST_MODEL','fixture-model')}},
          {'type':'response_item','payload':{'role':'user','content':(base/(ws.name+'.md')).read_text().rstrip()}}]
    f.write_text(''.join(json.dumps(item)+chr(10) for item in data))
    (base/'live').touch()
if key=='worktree ps':row={'worktrees':[{'path':str(ws),'agents':[{'orcaSessionId':session,'hasLivePty':True}]}]}
print(json.dumps({'ok':True,'result':row}))
''')
    executable(root/'bin/lsof','''#!/bin/sh
if test -f "$PLOT_SESSION_STATE_DIR/live"; then
    printf 'p%s\\nc%s\\nn%s\\n' "$TEST_PID" "${TEST_TOOL:-codex}" "$TEST_WS"
fi
exit 0
''')
    world.env.update(PLOT_SESSION_ORCA=str(fake), TEST_WS=str(ws),TEST_PID=str(os.getpid()))
"###;
    let hooks = serde_json::json!({"slopmeister-guard":{"PreToolUse":[{
        "matcher":"run_command",
        "hooks":[{"type":"command","command":slop_policy::hooks::AGY_GUARD,"timeout":10}]
    }]}});
    let result = Command::new("python3")
        .current_dir(root)
        .arg("-c")
        .arg(format!("{setup}{scenario}"))
        .arg(env!("CARGO_BIN_EXE_slop"))
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap())
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .env("TEST_HOOKS", hooks.to_string())
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
}

#[test]
fn legacy_redispatch_confirms_one_worker_and_replays_workspace() {
    run_session(
        r###"
    launch(world,str(repo),'slopmeister',name,'--tool','codex')
    note=ws/(name+'-NOTES.md')
    note.write_text('keep me')
    digest=hashlib.sha256(b'pinned').hexdigest()
    data=home/'.local/share/slop'
    binary=data/'releases'/digest/'slop'
    executable(binary,'pinned')
    binary.chmod(0o755)
    (data/'current').symlink_to('releases/'+digest)
    env={k:v for k,v in world.env.items() if not k.startswith('GIT_') and k!='PLOT_SESSION_NO_LAUNCH'}
    env['PATH']=str(home/'.local/bin')+':'+env['PATH']
    cwd=home
    def run(*args):
        p=subprocess.run([sys.argv[1],'--json',*args],env=env,cwd=cwd,input='Mode: freeform\n\nCheck it.',capture_output=True,text=True,timeout=35)
        assert not p.stderr,p.stderr
        return json.loads(p.stdout)
    import tomllib
    light=tomllib.loads(Path('assets/spine.toml').read_text())['tier']['light']['codex']['model']
    legacy=run('launch',str(repo),'slopmeister',name,'--redispatch','--tool','codex','--model',light,'--preflight')
    assert legacy['result']['worker']['tier']=='light',legacy
    reply=run('launch',str(repo),'slopmeister',name,'--redispatch','--tool','codex','--model','fixture-model','--confirm-timeout','2')
    assert reply['ok'] and reply['result']['confirmed'],reply
    assert not (world.state/(name+'.tier')).exists()
    result=run('workspace','check','--verify-only',str(ws))
    assert result['result']=={'worktree':str(ws),'task':name,'verified':True},result
    rules=ws/'AGENTS.md'
    original=rules.read_bytes()
    rules.write_bytes(original+b'changed')
    drift=run('workspace','check','--verify-only',str(ws))
    assert not drift['ok'] and 'changed' in drift['error'],drift
    rules.write_bytes(original)
    assert run('workspace','check','--verify-only',str(ws))['ok']
    identity=home/'.local/state/slop/launch'/(hashlib.sha256(str(ws).encode()).hexdigest()+'.json')
    assert identity.stat().st_mode&0o777==0o600
    assert json.loads(identity.read_text())['session_id']==reply['result']['session']
    stop=['launch',str(repo),'slopmeister',name,'--tool','codex','--abandon','--handoff']
    assert not run(*stop,str(home/'no-handoff'))['ok']
    assert (world.state/'live').exists() and identity.exists()
    stopped=run(*stop,str(note))
    assert stopped['ok'] and stopped['result']['abandoned'],stopped
    assert not identity.exists() and not (world.state/'live').exists()
    assert note.read_text()=='keep me'
    assert (world.state/'calls').read_text().splitlines().count('terminal create')==1
    cwd=home/'.orca/bots/sample'
    cwd.mkdir(parents=True)
    (cwd/'bot.json').write_text('{"id":"sample-id"}')
    import fcntl
    watch=cwd/'.slopmeister-tmp/worker-watch'
    watch.mkdir(mode=0o700,parents=True)
    lease=(watch/'timer-chat').open('w')
    os.fchmod(lease.fileno(),0o600)
    fcntl.flock(lease,fcntl.LOCK_EX)
    name='slopmeister-group'
    ws=repo/'.worktrees'/name
    env.update(TEST_WS=str(ws),ORCA_AGENT_SESSION_ID='chat')
    second=target(root/'companion')
    new=['launch',str(repo),'slopmeister',name,'--tool','codex','--model','fixture-model','--managed-by','bot:sample','--confirm-timeout','2']
    assert not run(*new,'--repository',str(repo),'--preflight')['ok'] and not ws.exists()
    assert not run(*new,'--push-branch',str(second),'feature','--preflight')['ok'] and not ws.exists()
    effort='model_reasoning_effort="high"'
    reply=run(*new,'--repository',str(second),'--push-branch',str(second),'feature','--','--no-alt-screen','-c',effort)
    assert reply['ok'],reply
    import tomllib
    trusted=tomllib.loads((Path(env['CODEX_HOME'])/'config.toml').read_text())['projects']
    assert trusted[str(repo)]['trust_level']=='trusted' and str(ws) not in trusted
    roster=json.loads((cwd/'.slopmeister-tmp/worker-watch/roster.json').read_text())
    assert len(roster['workers'])==1 and roster['workers'][0]['workspace']==str(ws)
    companion=ws/'.slopmeister-repos'/second.name
    assert (companion/'AGENTS.md').exists()
    from slopmeister.session import repositories
    assert len(repositories.members(ws))==2
    assert repositories.read(companion)['ship_target']['push']=='feature'
    status=run('workspace','repository','status','--workspace',str(ws))
    assert status['ok'] and len(status['result']['repositories'])==2,status
    extra=target(root/'extra')
    added=run('workspace','repository','add','--workspace',str(ws),'--repo',str(extra))
    assert added['ok'] and len(repositories.members(ws))==3,added
    assert not run('workspace','repository','add','--workspace',str(ws),'--repo',str(extra))['ok']
    overlay=home/'.config/slop/overlay/plots/slopmeister/target.md'
    overlay.parent.mkdir(parents=True,exist_ok=True)
    overlay.write_text('Updated fixture rules.\n')
    settings=ws/'.claude/access-settings.json'
    original=settings.stat().st_ino
    assert run('launch',str(repo),'slopmeister',name,'--tool','codex','--reload')['ok']
    assert settings.stat().st_ino==original,'reload replaced native settings'
    assert 'Updated fixture rules.' in (ws/'AGENTS.md').read_text()
    assert 'Updated fixture rules.' in (companion/'AGENTS.md').read_text()
    assert run('workspace','check','--verify-only',str(ws))['ok']
    assert (world.state/'calls').read_text().splitlines().count('terminal create')==2
    cwd=home
    env.pop('ORCA_AGENT_SESSION_ID')
    restart=['launch',str(repo),'slopmeister',name,'--tool','codex','--redispatch','--confirm-timeout','2']
    fence=home/'.local/state/slop/roster.json'
    fence.write_text(json.dumps(dict(drained=digest,plots={},active={})))
    fence.chmod(0o600)
    held=run(*restart)
    assert not held['ok'] and 'drained' in held['error'] and (world.state/'live').exists(),held
    fence.unlink()
    assert not run(*restart,'--model','different')['ok'] and (world.state/'live').exists()
    assert not run(*restart,'--','-c','model_reasoning_effort="low"')['ok'] and (world.state/'live').exists()
    restarted=run(*restart,'--model','fixture-model','--','--no-alt-screen','-c',effort)
    assert restarted['ok'],restarted
    command=(world.state/(name+'.command')).read_text()
    assert '--no-alt-screen' in command and 'fixture-model' in command and command.count(effort)==1
    assert repositories.read(ws)['manager_run']=='bot:sample'
    assert len(json.loads((home/'.orca/bots/sample/.slopmeister-tmp/worker-watch/roster.json').read_text())['workers'])==1
    remove=['workspace','remove',str(ws)]
    assert not run(*remove,'--force')['ok'] and ws.exists()
    own=['workspace','remove','--self','--stop-only',str(ws)]
    env.update(ORCA_TERMINAL_HANDLE='term_other')
    refused=run(*own)
    assert not refused['ok'] and 'calling worker' in refused['error'] and (world.state/'live').exists(),refused
    env.update(ORCA_TERMINAL_HANDLE='term_fixture')
    stopped=run(*own)
    assert stopped['ok'] and stopped['result']['pending'],stopped
    import time
    log=Path(stopped['result']['log'])
    for _ in range(100):
        if 'workspace kept' in log.read_text():break
        time.sleep(0.05)
    assert log.stat().st_mode&0o777==0o600 and 'Check it.' in log.read_text() and 'workspace kept' in log.read_text(),log.read_text()
    assert not (world.state/'live').exists() and companion.exists()
    env.pop('ORCA_TERMINAL_HANDLE')
    (companion/'keep.txt').write_text('unsaved')
    assert not run(*remove)['ok'] and (companion/'keep.txt').exists()
    (companion/'keep.txt').unlink()
    removed=run(*remove)
    assert removed['ok'] and not ws.exists(),removed
    assert subprocess.run(['git','-C',str(second),'show-ref','--verify','--quiet','refs/heads/'+name],env=env).returncode==0
    name='slopmeister-slot'
    ws=repo/'.worktrees'/name
    env.update(TEST_WS=str(ws),SLOT_STATE_DIR=str(home/'slots'))
    import socket
    with socket.socket() as probe:
        probe.bind(('0.0.0.0',0))
        port=probe.getsockname()[1]
    declaration=Path('assets/plots/slopmeister/plot.toml').read_text().replace('none = true',f'max = 2\n[slots.ports]\nSAMPLE_PORT = {port-2}')
    (overlay.parent/'plot.toml').write_text(declaration)
    slot=['slot','up',str(repo),'slopmeister',name,'--slot','2','--tool','codex','--model','fixture-model','--confirm-timeout','2']
    reply=run(*slot)
    assert reply['ok'],reply
    data=home/'slots/slopmeister-slot2'
    allocation=(ws/'.slot.env').read_bytes()
    assigned=f'SAMPLE_PORT={port}'.encode()
    assert allocation==(data/'.slot.env').read_bytes() and assigned in allocation.splitlines()
    down=['slot','down',str(repo),'slopmeister',name,'--slot','2']
    assert not run(*down,'--force')['ok'] and data.exists()
    (world.state/'live').unlink()
    (ws/'.slot.env').write_bytes(allocation.replace(assigned,f'SAMPLE_PORT={port-1}'.encode()))
    assert not run(*down)['ok'] and ws.exists() and data.exists()
    (ws/'.slot.env').write_bytes(allocation)
    assert not run('workspace','remove',str(ws),'--force')['ok']
    released=run(*down)
    assert released['ok'] and not ws.exists() and not data.exists(),released
    assert not (identity.parent/(hashlib.sha256(str(ws).encode()).hexdigest()+'.json')).exists()
    data=home/'.local/share/slop'
    pinned='#!/bin/sh\nexec "$TEST_SLOP" "$@"\n'
    digest=hashlib.sha256(pinned.encode()).hexdigest()
    binary=data/'releases'/digest/'slop'
    executable(binary,pinned)
    binary.chmod(0o755)
    (data/'current').unlink()
    (data/'current').symlink_to('releases/'+digest)
    (overlay.parent/'plot.toml').write_text(declaration.replace('shipping = "allow"','shipping = "deny"'))
    env.update(TEST_SLOP=sys.argv[1],SLOPMEISTER_PROMPT_ROUTE='bot:foreign')
    client="""#!/usr/bin/env python3
from pathlib import Path
import json,sys,os,time,sqlite3,datetime
ws=Path.cwd()
store=Path.home()/'.gemini/antigravity-cli'
base=Path(os.environ['PLOT_SESSION_STATE_DIR'])
session='00000000-0000-4000-8000-000000000002'
if sys.argv[1]=='session':
    print(json.dumps([dict(created=int(time.time()*1000),directory=str(ws),id=session)]))
elif sys.argv[1]=='export':
    info=dict(id=session,directory=str(ws))
    text=(base/(ws.name+'.md')).read_text().rstrip()
    print(json.dumps(dict(info=info,messages=[dict(info=dict(role='user'),parts=[dict(type='text',text=text)]),dict(info=dict(role='assistant',providerID='fixture',modelID='model'))])))
else:
    assert os.environ['SLOPMEISTER_PROMPT_ROUTE']==''
    assert os.environ['SLOPMEISTER_SECRET_BROKER']=='1'
    assert sys.argv[-1]==(base/(ws.name+'.md')).read_text().rstrip()
    if os.environ['TEST_TOOL']=='opencode':
        assert sys.argv[1:-1]==[str(ws),'-m','fixture/model','--prompt']
        config=json.loads(os.environ['OPENCODE_CONFIG_CONTENT'])
        assert config['permission']['bash']['git push *']=='deny'
        assert config['permission']['bash']['fixture blocked *']=='deny'
        assert config['agent']['build']['permission']['bash']['?git? ?push? *']=='deny'
    else:
        assert sys.argv[-2]=='-i'
        assert json.loads(sys.argv[2])['trustedWorkspaces']==[str(ws)]
        assert 'command(git push *)' in json.loads(os.environ['SLOPMEISTER_AGY_DENY'])
        with sqlite3.connect(store/'conversation_summaries.db') as db:
            db.execute('create table conversation_summaries(conversation_id,workspace_uris,last_modified_time)')
            db.execute('insert into conversation_summaries values(?,?,CURRENT_TIMESTAMP)',(session,json.dumps([ws.as_uri()])))
        folder=store/'brain'/session/'.system_generated/logs'
        folder.mkdir(parents=True)
        now=datetime.datetime.now(datetime.UTC).isoformat()
        user=dict(type='USER_INPUT',created_at=now,content='<USER_REQUEST>'+chr(10)+sys.argv[-1]+chr(10)+'</USER_REQUEST>')
        model=dict(type='PLANNER_RESPONSE',model='fixture/model')
        for file in ('transcript.jsonl','transcript_full.jsonl'):
            (folder/file).write_text(json.dumps(user)+chr(10)+json.dumps(model)+chr(10))
"""
    for tool in ('opencode','agy'):
        name='slopmeister-'+tool
        ws=repo/'.worktrees'/name
        env.update(TEST_WS=str(ws),TEST_TOOL=tool)
        executable(root/'bin'/tool,client)
        args=['launch',str(repo),'slopmeister',name,'--tool',tool,'--model','fixture/model','--confirm-timeout','3']
        rules=home/'.config/slop/overlay/permissions.toml'
        if tool=='opencode':
            rules.write_text(Path('src/permissions.toml').read_text().replace('"glab auth", "glab config"','"glab auth", "glab config", "fixture blocked"'))
            rules.chmod(0o600)
        if tool=='agy':
            rules.unlink()
            refused=run(*args,'--preflight')
            assert not refused['ok'] and 'agy guard' in refused['error'] and not ws.exists(),refused
            store=home/'.gemini/antigravity-cli'
            store.mkdir(parents=True,exist_ok=True)
            (store/'settings.json').write_bytes(Path('dist/agy/settings.json').read_bytes())
            (store/'settings.json').chmod(0o644)
            hooks=home/'.gemini/config/hooks.json'
            hooks.parent.mkdir(parents=True,exist_ok=True)
            hooks.write_text(os.environ['TEST_HOOKS'])
            (home/'.local/bin/slop').symlink_to(sys.argv[1])
        reply=run(*args)
        assert reply['ok'] and reply['result']['session'].endswith('0002'),reply
        mailbox=world.state/(name+'.run')
        assert mailbox.read_text().strip()=='run_fixture' and mailbox.stat().st_mode&0o777==0o600
        assert run('workspace','check','--verify-only',str(ws))['ok']
        (world.state/'live').unlink()
    executable(root/'bin/gh',"""#!/usr/bin/env python3
from pathlib import Path
import sys, json, os
base=Path(os.environ['PLOT_SESSION_STATE_DIR'])
claims=base/'claimed'
assert sys.argv[1:5]==['api','--hostname','github.com','-X']
method,path=sys.argv[5:7]
label={'name':'agent:claimed'}
if (method,path)==('GET','repos/example/demo/issues/17'):
    reply=dict(number=17,state='open',labels=[label] if claims.exists() else [])
elif (method,path)==('GET','repos/example/demo/labels?per_page=100&page=1'):
    reply=[label]
else:
    assert (method,path)==('POST','repos/example/demo/issues/17/labels')
    assert sys.argv[7:]==['-f','labels[]=agent:claimed']
    assert (base/'live').exists()
    with claims.open('a') as log: print('claimed',file=log)
    reply=[label]
print(json.dumps(reply))
""")
    repo=target(root/'claimed')
    subprocess.run(['git','-C',str(repo),'remote','add','origin','https://github.com/example/demo.git'],check=True,env=env)
    name='slopmeister-managed'
    ws=repo/'.worktrees'/name
    (overlay.parent/'plot.toml').unlink()
    checkout=home/'.slopmeister/checkout'
    checkout.mkdir(parents=True,exist_ok=True)
    checkout.rename(root/'installed')
    checkout.symlink_to(root/'installed',target_is_directory=True)
    records=checkout/'tmp/plot-session'
    records.parent.mkdir()
    world.state.rename(records)
    world.env['PLOT_SESSION_STATE_DIR']=env['PLOT_SESSION_STATE_DIR']=str(records)
    env.pop('TEST_TOOL')
    cwd=home/'.orca/bots/sample'
    env.update(TEST_WS=str(ws),ORCA_AGENT_SESSION_ID='chat')
    managed=['launch',str(repo),'slopmeister',name,'--issue-id','17','--tool','codex','--model','fixture-model','--managed-by','bot:sample','--confirm-timeout','3']
    count=lambda:(world.state/'calls').read_text().splitlines().count('terminal create')
    before=count()
    reply=run(*managed)
    assert reply['ok'] and reply['result']['confirmed'],reply
    assert run('workspace','check','--verify-only',str(ws))['ok']
    from slopmeister.claims import evidence
    receipt=evidence.read(evidence.receipt_path(ws))
    assert receipt['phase']=='claimed' and receipt['issue']==17
    assert receipt['kickoff']==str((records/(name+'.md')).resolve())
    evidence.delivery_evidence(receipt)
    repeat=run(*managed)
    assert not repeat['ok'] and 'workspace exists' in repeat['error'],repeat
    home.chmod(0o700)
    ssh=home/'.ssh'
    ssh.mkdir(mode=0o700,exist_ok=True)
    (ssh/'slopmeister-remote.conf').write_text('Host sample\n')
    (ssh/'slopmeister-remote.conf').chmod(0o600)
    executable(root/'bin/ssh','#!/bin/sh\nexport HOME="$TEST_REMOTE_HOME"\nexec "$TEST_SLOP" remote-stdio\n')
    config=home/'.config/slop'
    config.chmod(0o700)
    (config/'host').write_text('sample')
    (config/'hosts.json').write_text('{"agent_hosts":{"hosts":{"sample":{}}}}')
    (config/'config.toml').write_text('[features]\norca=true\ngithub=true\n')
    for file in ('host','hosts.json','config.toml'):
        (config/file).chmod(0o600)
    other='slopmeister-second'
    import shutil
    sender=root/'sender'
    sender.mkdir(mode=0o700)
    shutil.copytree(ssh,sender/'.ssh')
    env.update(HOME=str(sender),TEST_REMOTE_HOME=str(home))
    conflict=run('launch',str(repo),'slopmeister',other,'--issue-id','17','--tool','claude','--host','sample')
    assert not conflict['ok'] and 'already claimed' in conflict['error'],conflict
    assert not (ws.parent/other).exists()
    head=subprocess.check_output(['git','-C',str(ws),'rev-parse','HEAD'],env=env,text=True).strip()
    push=['mail','bot-clear-push','--workspace',str(ws),'--host','sample','--to','term_fixture','--subject','test','--body',head,'--head',head]
    verified=run(*push)
    assert verified['ok'] and verified['result']['cleared'],verified
    stale=run(*push[:-3],'deadbee','--head','deadbee')
    assert not stale['ok'] and not stale['result']['sent'],stale
    assert (world.state/'calls').read_text().splitlines().count('orchestration send')==1
    assert count()==before+1 and (world.state/'claimed').read_text().splitlines()==['claimed']
    roster=json.loads((cwd/'.slopmeister-tmp/worker-watch/roster.json').read_text())
    assert sum(worker['workspace']==str(ws) for worker in roster['workers'])==1
"###,
    );
}

#[test]
fn paused_launch_and_delivered_tiers() {
    run_session(
        r###"
    world.state.mkdir()
    data=home/'.local/share/slop'
    release=Path('releases')/hashlib.sha256(b'pinned').hexdigest()
    executable(data/release/'slop','pinned').chmod(0o755)
    (data/'current').symlink_to(release)
    env={k:v for k,v in world.env.items() if not k.startswith('GIT_') and k!='PLOT_SESSION_NO_LAUNCH'}
    env['PATH']=str(home/'.local/bin')+':'+env['PATH']
    def run(*args, tool='codex'):
        p=subprocess.run([sys.argv[1],'--json','launch',str(repo),'slopmeister',name,'--tool',tool,
                          '--confirm-timeout','2',*args],env=env,cwd=home,input='Mode: freeform\n\nCheck it.',
                         capture_output=True,text=True,timeout=15)
        return json.loads(p.stdout)
    config=home/'.config/slopmeister/models.toml'
    config.parent.mkdir(parents=True,exist_ok=True)
    record=world.state/(name+'.tier')
    end='until=2099-01-01T00:00:00Z'
    for tool in ('claude','agy','codex'):
        config.write_text(f"[pause.{tool}]\nreason='quota'\n{end}")
        for flags in [(),('--preflight',)]:
            reply=run(*flags,tool=tool)
            assert not reply['ok'] and tool+' is paused until' in reply['error'] and 'quota' in reply['error'],reply
        assert not ws.exists() and not record.exists() and not (world.state/'calls').exists()
    pause=config.read_text()
    config.write_text(pause.replace('2099','2000'))
    assert run('--preflight','--kind','routine')['result']['worker']['tier']=='light'
    assert 'light tier unavailable' in run('--preflight','--kind','review','--tier','light','why')['error']
    assert 'printable reason' in run('--preflight','--tier','default',' ')['error']
    assert run('--preflight','--kind','hard','--set','worker.effort=xhigh')['result']['worker']['effort']=='xhigh'
    assert run('--preflight','--kind','review','--set','worker.tier=advanced')['result']['worker']['tier']=='advanced'
    config.rename(home/'models')
    config.symlink_to(home/'models')
    override="[light.codex]\nmodel='fixture-model'\neffort='medium'\n"+end
    config.write_text(override)
    choice=run('--preflight','--kind','routine')['result']['worker']
    assert choice==dict(tier='light',model='fixture-model',effort='medium',tool='codex'),choice
    assert run('--preflight','--model','alias')['result']['worker']['model']=='alias'
    import tomllib
    tiers=tomllib.loads(Path('assets/spine.toml').read_text())['tier']
    for tool in ('claude','codex'):
        model=tiers['light'][tool]['model']
        assert run('--preflight','--model',model)['result']['worker']==choice
    assert not record.exists()
    second=target(root/'companion')
    other=home/'other'
    other.write_text('preserve')
    record.symlink_to(other)
    reply=run('--kind','routine','--repository',str(second),'--push-branch',str(second),'feature')
    assert not record.is_symlink() and other.read_text()=='preserve',reply
    assert reply['ok'] and reply['result']['confirmed'],reply
    expected=dict(tier='light',kind='routine',reason='',model='fixture-model',branches=['feature',name])
    assert record.stat().st_mode&0o777==0o600 and record.read_bytes().endswith(b'\n')
    assert json.loads(record.read_text())==expected
    config.write_text(pause)
    assert 'paused' in run('--redispatch')['error'] and (world.state/'live').exists()
    record.unlink()
    assert run('--confirm')['ok'] and json.loads(record.read_text())==expected
    light=tiers['light']['codex']['model']
    config.write_text(override.replace('light','default').replace('fixture-model',light))
    promoted=run('--redispatch','--tier','default','  needs judgment AWS_SECRET_ACCESS_KEY=fixture  ')
    assert 'delivery unconfirmed' in promoted['error'],promoted
    assert json.loads(record.read_text())==expected
    config.write_text('')
    assert run('--redispatch','--preflight')['result']['worker']['tier']=='light'
    transcript=next((Path(env['CODEX_HOME'])/'sessions').glob('rollout-*.jsonl'))
    transcript.write_text(transcript.read_text().replace('fixture-model',light))
    assert run('--confirm')['ok']
    assert json.loads(record.read_text())==dict(expected,tier='default',model=light,reason='needs judgment [REDACTED_ENV]=[REDACTED]')
    record.unlink()
    config.write_text(override)
    env['TEST_MODEL']=tiers['default']['codex']['model']
    retired=run('--redispatch')
    assert retired['ok'],retired
    assert json.loads(record.read_text())==dict(expected,tier='default',kind='',model=env['TEST_MODEL'])
    config.unlink()
    assert run('--redispatch','--preflight')['result']['worker']['model']==env['TEST_MODEL']
"###,
    );
}
