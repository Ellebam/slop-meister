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
