pub(super) const SCENARIO: &str = r###"
    executable(root/'bin/gh',"""#!/usr/bin/env python3
from pathlib import Path
import sys, json, os
base=Path(os.environ['PLOT_SESSION_STATE_DIR'])
claims=base/'claimed'
assert sys.argv[1:5]==['api','--hostname','github.com','-X']
method,path=sys.argv[5:7]
label={'name':'agent:claimed'}
if (method,path)==('GET','repos/example/demo/issues/17'):
    reply=dict(number=17,state='closed' if (base/'closed').exists() else 'open',labels=[label] if claims.exists() else [])
elif (method,path)==('GET','repos/example/demo/labels?per_page=100&page=1'):
    reply=[label]
elif (method,path)==('DELETE','repos/example/demo/issues/17/labels/agent%3Aclaimed'):
    assert not (base/'live').exists()
    claims.unlink()
    reply=[]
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
    tracked={
        '.claude/commands/x.md':'COMMITTED_77',
        '.claude/settings.local.json':'{}',
        '.codex/config.toml':'CODEX_MARKER_77',
        'nested/.agents/settings':'NESTED_MARKER_77',
        '.mcp.json':'{}',
        'AGENTS.md':'upstream',
    }
    for path,content in tracked.items():
        (repo/path).parent.mkdir(parents=True,exist_ok=True)
        (repo/path).write_text(content)
    subprocess.run(['git','add','.'],cwd=repo,env=env,check=True)
    subprocess.run(['git','-c','user.name=Sample','-c','user.email=sample@example.invalid','commit','-qm','Config'],cwd=repo,env=env,check=True)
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
    git=['git','-C',str(ws)]
    subprocess.run(git+['update-ref','refs/remotes/origin/main',head],check=True,env=env)
    subprocess.run(git+['symbolic-ref','refs/remotes/origin/HEAD','refs/remotes/origin/main'],check=True,env=env)
    patterns=root/'patterns'
    patterns.write_text('SYNTHETIC_99')
    patterns.chmod(0o600)
    env['SLOPMEISTER_PRIVATE_PATTERNS']=str(patterns)
    verified=run(*push,'--check-leak')
    assert verified['ok'] and verified['result']['cleared'],verified
    assert verified['result']['checks']['leak_scan'] is True
    assert not (ws/'.claude/commands/x.md').exists()
    assert not (ws/'nested/.agents/settings').exists()
    assert 'CODEX_MARKER_77' not in (ws/'.codex/config.toml').read_text()
    for marker in ('COMMITTED_77','CODEX_MARKER_77','NESTED_MARKER_77'):
        patterns.write_text(marker)
        denied=run(*push,'--check-leak')['result']
        assert denied['checks']['leak_scan'] is False and denied['sent'] is False,denied
        assert marker not in str(denied)
    patterns.write_text('SYNTHETIC_99')
    leak=ws/'untracked'
    leak.write_bytes(b'\xffSYNTHETIC_99')
    blocked=run(*push,'--check-leak')
    assert blocked['result']['checks']['leak_scan'] is False and blocked['result']['sent'] is False,blocked
    assert 'SYNTHETIC_99' not in str(blocked) and '--inventory' in blocked['result']['error']
    leak.unlink()
    env['HOME']=str(home)
    local=ws/'.claude/settings.local.json'
    assert not local.exists()
    local.write_text('SYNTHETIC_99')
    denied=run('quality','--inventory','--root',str(ws))
    assert not denied['ok'] and 'private identifier' in str(denied) and 'SYNTHETIC_99' not in str(denied),denied
    local.unlink()
    delivered=ws/'AGENTS.md'
    original=delivered.read_bytes()
    delivered.write_bytes(original+b'changed')
    denied=run('quality','--inventory','--root',str(ws))
    assert not denied['ok'] and 'workspace check' in str(denied),denied
    delivered.write_bytes(original)
    assert run('quality','--inventory','--root',str(ws))['ok']
    env['HOME']=str(sender)
    stale=run(*push[:-3],'deadbee','--head','deadbee')
    assert not stale['ok'] and not stale['result']['sent'] and '--head' in stale['result']['error'],stale
    assert (world.state/'calls').read_text().splitlines().count('orchestration send')==1
    assert count()==before+1 and (world.state/'claimed').read_text().splitlines()==['claimed']
    roster=json.loads((cwd/'.slopmeister-tmp/worker-watch/roster.json').read_text())
    assert sum(worker['workspace']==str(ws) for worker in roster['workers'])==1

    env.update(HOME=str(home))
    def cleanup(ws,closed):
        def claim(action):
            return run('claims',action,'--workspace',str(ws))
        def remove():
            return run('workspace','remove',str(ws))
        state=home/'.local/state/slop'
        key=hashlib.sha256(str(ws).encode()).hexdigest()
        pin=state/'launch-refs'/f'{key}.{ws.stat().st_dev}.{ws.stat().st_ino}.json'
        identity=state/'launch'/(key+'.json')
        assert identity.exists() and pin.exists()
        current=claim('inspect')['result']
        assert current['receipt']['phase']=='claimed' and current['processes'],current
        assert current['issue']['state']=='open'
        busy=claim('release')
        assert busy['error']=='release requires a stopped worker',busy
        (records/'live').unlink()
        assert remove()['error']=='active or uncertain issue claim'
        if closed:
            (records/'closed').touch()
            refused=claim('release')
            assert refused['error']=='release requires an open issue and stopped worker',refused
        assert (records/'claimed').exists()
        done=claim('close' if closed else 'release')
        phase='closed' if closed else 'released'
        assert done['ok'] and done['result']['phase']==phase,done
        after=claim('inspect')['result']
        assert after['receipt']['phase']==phase and not after['processes']
        assert after['issue']['state']==('closed' if closed else 'open')
        assert after['issue']['labels']==[] and not (records/'claimed').exists()
        scratch=ws/'unsaved.txt'
        scratch.write_text('keep')
        dirty=remove()
        assert dirty['error']=='workspace contains unsaved work',dirty
        assert scratch.read_text()=='keep' and pin.exists() and identity.exists()
        scratch.unlink()
        removed=remove()
        assert removed['ok'],removed
        assert not ws.exists() and not pin.exists() and not identity.exists()
        git=['git','-C',str(repo)]
        listing=subprocess.check_output(git+['worktree','list','--porcelain'],env=env,text=True)
        assert str(ws) not in listing
        assert subprocess.check_output(git+['rev-parse','refs/heads/'+ws.name],env=env,text=True).strip()==head
    cleanup(ws,False)
    managed[3]='slopmeister-complete'
    ws=repo/'.worktrees'/managed[3]
    env.update(TEST_WS=str(ws))
    again=run(*managed)
    assert again['ok'],again
    cleanup(ws,True)
"###;
