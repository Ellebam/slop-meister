use super::run_session;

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
