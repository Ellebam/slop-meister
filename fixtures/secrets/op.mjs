// Exercise the installed alias against a private provider and approval recorder.
import { createHash } from 'node:crypto'
import assert from 'node:assert/strict'
import { execFile, spawn } from 'node:child_process'
import { EventEmitter, once } from 'node:events'
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, realpathSync, rmSync, symlinkSync, writeFileSync } from 'node:fs'
import { createServer } from 'node:http'
import { tmpdir } from 'node:os'
import { promisify } from 'node:util'

const run = promisify(execFile)
// The macOS agent socket below HOME has a fixed path limit.
const home = realpathSync(mkdtempSync((process.platform === 'darwin' ? '/tmp' : tmpdir()) + '/slop-approval-'))
const cli = home + '/bin/op'
const env = {
  HOME: home, PATH: home + '/bin:' + home + '/real:/usr/bin:/bin',
  SLOPMEISTER_SECRET_BROKER: '1', SLOPMEISTER_PHONE_SESSION: '1',
  XDG_RUNTIME_DIR: home, TMPDIR: 'child root', OP_CONNECT_TOKEN: 'hidden-marker',
}
let questions, reads, receipt, verdict, withdrawn
const polled = new EventEmitter()
const server = createServer(async (req, res) => {
  if (req.method === 'POST') {
    let body = ''
    for await (const chunk of req) body += chunk
    const data = JSON.parse(body)
    if (data.withdraw) {
      withdrawn.push(data)
      return res.end('{"accepted":true}')
    }
    questions.push(data)
    if (receipt === 'lost') return res.destroy()
    res.end(JSON.stringify({ accepted: receipt }))
  } else {
    reads.push(req.headers.authorization === 'Bearer inert')
    if (verdict === 'lost') return res.writeHead(404).end()
    if (verdict === 'changed') {
      writeFileSync(home+'/stage/ikarus-aarch64-apple-darwin','changed')
      verdict = 'approved'
    }
    res.end(JSON.stringify({ attributes: { decisions: { [questions.at(-1).id]: verdict } } }))
    polled.emit('read')
  }
})

function setup() {
  const put = (name, data, mode = 0o600) => writeFileSync(home + '/' + name, data, { mode })
  for (const dir of ['bin','real','.local/bin','work/.claude','.local/state/slop/launch','.config/slop','.config/slopmeister/op']) {
    mkdirSync(home + '/' + dir, { recursive: true, mode: 0o700 })
  }
  symlinkSync(process.argv[2], cli)
  put('real/op', '#!/bin/sh\n' + String.raw`set -eu
if test -f "$HOME/offline"; then
  test "$OP_BIOMETRIC_UNLOCK_ENABLED" = true
  if printenv OP_SERVICE_ACCOUNT_TOKEN OP_SESSION OP_SESSION_demo | grep -q .; then exit 96; fi
fi
touch "$HOME/call"
test "$TMPDIR" = "$XDG_RUNTIME_DIR"
if test "$1" = item; then
  echo '[{"vault":{"id":"a","name":"First"},"id":"x","title":"Entry",
         "category":"Login","notes":"hidden-marker"}]'
  exit
fi
test "$1" = run
if test -f "$HOME/disposable"; then
  test "$SIGNING_KEY" = "op://Business/slop-trial-signing/private key?ssh-format=openssh"
  test "$OP_BIOMETRIC_UNLOCK_ENABLED" = false
  SIGNING_KEY=$(cat "$HOME/disposable")
  export SIGNING_KEY
fi
shift
while test "$1" != --; do shift; done
shift
exec "$@"
`, 0o700)
  put('.config/slop/config.toml', '[features]\nonepassword=true\nhome_assistant=true\n')
  const dir = '.config/slopmeister/op/'
  put(dir + 'tiers.json', '{"tier-one":[{"name":"First"}],"tier-two":[{"name":"Other"},{"name":"Business"}]}')
  for (const tier of ['one','two']) put(dir + 'tier-' + tier + '.token', 'hidden-marker')
  const url = 'http://127.0.0.1:' + server.address().port
  put(dir + 'home-assistant.json', JSON.stringify({ask_url:url+'/ask',answer_url:url+'/answer',token:'inert'}))
  put('one','A=op://First/Item/value\nB=old\n')
  put('two','A=op://Other/Item/value\nB=updated\nC=$B\n')
  put('bad','PYTHONPATH=hidden-marker\n')
  put('unknown','A=op://Unknown/Item/value\n')
  put('invalid','A=op://Unknown\n')
}

const request = ['run','--env-file=one','--env-file','two','--','sh','-c',
  'test -z "$OP_SERVICE_ACCOUNT_TOKEN$OP_CONNECT_TOKEN" && test "$TMPDIR" = "child root" && ' +
  'test "$C" = updated && test "$A" = op://Other/Item/value && printf ok && exit 23']
const outer = ['tier-two','--reason','Verify access','--','op']
const strict = ['tier-two','--reason','Verify access','--require-home-assistant','--','op']
const messages = new Map()
async function exercise(args, code = 1, called = false, accepted = true) {
  questions = []
  reads = []
  withdrawn = []
  receipt = accepted
  verdict = called ? 'approved' : 'denied'
  rmSync(home + '/call', { force:true })
  const { stdout, stderr, code: status = 0 } = await run(cli, args, { env, cwd: home, timeout: 10000 }).catch(e => e)
  assert.ok(!(stdout + stderr).includes('hidden-marker'))
  assert.equal(status, code, args[0])
  assert.equal(existsSync(home + '/call'), called)
  if (code === 23) assert.equal(stdout,'ok')
  if (called && args.includes('metadata')) assert.equal(JSON.parse(stdout)[0].title,'Entry')
  if (args[0] !== 'tier-two') return assert.equal(questions.length, 0)
  assert.equal(questions.length, 1)
  assert.deepEqual(reads, accepted === true ? [true] : [])
  const [question] = questions
  assert.equal(question.seconds,1800)
  // A question without an accepted receipt can wait on the phone, a decided one cannot.
  assert.deepEqual(withdrawn, accepted === true ? [] : [{ id: question.id, withdraw: true }])
  assert.equal(question.id.length,32)
  assert.match(question.message,/Verify access/)
  assert.ok(!JSON.stringify(question).includes('hidden-marker'))
  const key = JSON.stringify([env.SLOPMEISTER_SESSION_WORKSPACE,args])
  if (messages.has(key)) assert.equal(messages.get(key),question.message)
  messages.set(key,question.message)
}

// A stopped command takes its question off the phone and still ends by its signal,
// also when nobody reads its messages.
async function interrupted(signal) {
  questions = []
  reads = []
  withdrawn = []
  receipt = true
  verdict = undefined
  rmSync(home + '/call', { force:true })
  const child = spawn(cli, [...outer,...request], { env, cwd: home, stdio: ['ignore','ignore','pipe'], timeout: 10000, killSignal: 'SIGKILL' })
  child.stderr.destroy()
  const read = once(polled,'read')
  const ended = once(child,'exit')
  await Promise.race([read,ended])
  child.kill(signal)
  assert.deepEqual(await ended,[null,signal])
  assert.deepEqual(withdrawn,[{ id: questions[0].id, withdraw: true }])
  assert.equal(existsSync(home + '/call'),false)
}

// The updater tests start with signed files. Exercise the Mac approval boundary itself.
async function trial() {
  const revision = 'ab'.repeat(20)
  const stage = home + '/stage'
  const key = home + '/crates/slop-setup/src/update'
  mkdirSync(key, {recursive:true})
  mkdirSync(stage)
  const targets = ['aarch64-apple-darwin', 'x86_64-unknown-linux-gnu']
  for (const target of targets) writeFileSync(stage+'/ikarus-'+target, target)
  const sign = process.cwd()+'/.github/scripts/sign.sh'
  writeFileSync(home+'/bin/git', '#!/bin/sh\necho "'+revision+'\trefs/heads/main"\n',{mode:0o700})
  await run('ssh-keygen',['-q','-t','ed25519','-N','','-f',home+'/disposable'],{env})
  // The release key differs, so a signature needs the trial key.
  writeFileSync(key+'/release.pub','ssh-ed25519 other\n')
  writeFileSync(key+'/trial.pub','')
  const attempt = async (sha, decision, accepted, status) => {
    questions = []
    withdrawn = []
    verdict = decision
    receipt = accepted
    rmSync(home+'/call',{force:true})
    const result = await run('/bin/bash',[sign,'trial',sha,stage],{env:{...env,TMPDIR:home},cwd:home,timeout:15000}).catch(e=>e)
    assert.ok(!(result.stdout+result.stderr).includes('PRIVATE KEY'))
    assert.equal(result.code ?? 0,status)
    assert.equal(existsSync(home+'/call'),status === 0 || decision === 'changed')
    const asked = sha === revision && decision !== 'offline'
    if (decision === 'offline') assert.match(result.stderr,/Home Assistant is required but unreachable/)
    if (decision === 'changed') assert.ok(result.stdout.includes('FAILED'))
    assert.equal(questions.length,asked ? 1 : 0,result.stderr)
    for (const target of targets) {
      assert.equal(existsSync(stage+'/ikarus-'+target+'.sig'),status === 0)
      if (!asked) continue
      const digest = createHash('sha256').update(target).digest('hex')
      assert.ok(result.stdout.includes(digest))
      assert.ok(questions[0].message.split('\n')[0].includes(revision))
      assert.ok(questions[0].message.includes(target) && questions[0].message.includes(digest))
    }
  }
  const missing = await run('/bin/bash',[sign,'trial',revision,stage],{env,cwd:home,timeout:5000}).catch(e=>e)
  assert.equal(missing.code,1)
  assert.match(missing.stderr,/public trial key is missing/)
  copyFileSync(home+'/disposable.pub',key+'/trial.pub')
  // Stock macOS Bash does not reliably exit on a failed [[ ... ]] under set -e.
  for (const [mode,markers] of [['release',env],['trial',{HOME:home,PATH:env.PATH,ORCA_TERMINAL_HANDLE:'bot'}]]) {
    rmSync(home+'/call',{force:true})
    const refusal = await run('/bin/bash',[sign,mode,revision,stage],{env:markers,cwd:home,timeout:5000}).catch(e=>e)
    assert.equal(refusal.code,1)
    assert.equal(existsSync(home+'/call'),false)
    assert.ok(!existsSync(stage+'/signing.env'))
  }
  await attempt('cd'.repeat(20),'approved',true,1)
  await attempt(revision,'denied',true,1)
  await attempt(revision,'approved','lost',1)
  await attempt(revision,'lost',true,1)
  await attempt(revision,'changed',true,1)
  writeFileSync(stage+'/ikarus-'+targets[0],targets[0])
  await attempt(revision,'approved',true,0)
  for (const target of targets) rmSync(stage+'/ikarus-'+target+'.sig')
  await new Promise(resolve => server.close(resolve))
  await attempt(revision,'offline',true,1)
  rmSync(home+'/disposable')
}

try {
  server.listen(0,'127.0.0.1')
  await once(server,'listening')
  setup()
  for (const args of ['documents get','read op://First/Item/value','inject','--account example run -- true',
    'run --env-file unknown -- true','run --env-file invalid -- true','run -- op desktop -- true',
    'desktop -- op metadata --vault First','items --format=json get','run --no-masking -- true',
    'run --env-file=bad -- true']) await exercise(args.split(' '))
  await exercise(['desktop','--','op','run','--no-masking','--','true'],2)
  await exercise(['run','--env-file=one','--','true'],0,true)
  await exercise(['desktop','--','op','run','--','true'],0,true)
  await exercise(request)
  await exercise([...outer,...request],23,true)
  await exercise([...outer,'metadata','--vault','First','--search','entry'],0,true)
  await exercise([...outer,...request])
  await exercise([...outer,...request],1,false,false)
  for (const signal of ['SIGINT','SIGTERM','SIGHUP']) await interrupted(signal)
  const workspace = home+'/work'
  env.SLOPMEISTER_SESSION_WORKSPACE = workspace
  delete env.SLOPMEISTER_PHONE_SESSION
  const denied = '{"permissions":{"deny":["Bash(blocked)"]}}'
  writeFileSync(workspace+'/.claude/access-settings.json',denied,{mode:0o600})
  mkdirSync(workspace+'/.slopmeister-config',{mode:0o700})
  writeFileSync(workspace+'/.slopmeister-config/state.json',JSON.stringify({
    files:{'.claude/access-settings.json':[createHash('sha256').update(denied).digest('hex'),0o600]}
  }),{mode:0o600})
  const file = home+'/.local/state/slop/launch/'+createHash('sha256').update(workspace).digest('hex')+'.json'
  const identity = state => writeFileSync(file, JSON.stringify({
    version:1,state,workspace,task:'work',tool:'claude',session_id:'00000000-0000-4000-8000-000000000001'
  }),{mode:0o600})
  identity('confirmed')
  writeFileSync(home+'/.local/bin/op','#!/bin/sh\nexit 88\n',{mode:0o700})
  mkdirSync(home+'/alias')
  symlinkSync(home+'/.local/bin/op',home+'/alias/op')
  mkdirSync(home+'/old')
  writeFileSync(home+'/old/op','#!/bin/sh\n# from slopmeister.session.secret_run import main\nexit 89\n',{mode:0o700})
  mkdirSync(home+'/bash')
  writeFileSync(home+'/bash/op','#!/bin/bash\n# exec "$python" -P -s -m slopmeister.session.secret_run "$@"\nexit 90\n',{mode:0o700})
  env.PATH = home+'/bin:'+home+'/alias:'+home+'/.local/bin:'+home+'/old:'+home+'/bash:'+home+'/real:/usr/bin:/bin'
  await exercise(['run','--env-file=one','--','true'],0,true)
  await exercise([...outer,...request],23,true)
  await exercise([...outer,...request])
  await exercise([...outer,...request],1,false,false)
  await exercise([...outer,...request],1,false,'lost')
  await exercise([...strict,...request],23,true)
  await exercise([...strict,...request])
  await exercise([...strict,...request],1,false,'lost')
  for (const key of ['OP_SESSION','OP_SESSION_demo','OP_BIOMETRIC_UNLOCK_ENABLED']) {
    writeFileSync(home+'/bad',key+'=inert\n')
    await exercise(['run','--env-file=bad','--','true'])
  }
  if (process.platform === 'darwin') await trial()
  else await new Promise(resolve => server.close(resolve))
  writeFileSync(home+'/offline','')
  Object.assign(env,{OP_SERVICE_ACCOUNT_TOKEN:'inert', OP_SESSION:'inert', OP_SESSION_demo:'inert', OP_BIOMETRIC_UNLOCK_ENABLED:'false'})
  const offline = async (args, code, called) => {
    rmSync(home+'/call',{force:true})
    const result = await run(cli,args,{env,cwd:home,timeout:10000}).catch(e=>e)
    assert.equal(result.code ?? 0,code)
    assert.equal(existsSync(home+'/call'),called)
    assert.equal(result.stderr.includes('1Password app'),called)
    assert.ok(!(result.stdout+result.stderr).includes('hidden-marker'))
  }
  identity('pending')
  await offline([...outer,...request],1,false)
  identity('confirmed')
  await offline(request,1,false)
  await offline([...strict,...request],1,false)
  await offline([...strict,'run','--env-file=one','--','true'],1,false)
  await offline([...outer,'run','--env-file=two','--','blocked'],1,false)
  await offline([...outer,...request],23,true)
  await offline([...outer,'metadata','--vault','First','--search','entry'],0,true)
  delete env.SLOPMEISTER_SESSION_WORKSPACE
  env.SLOPMEISTER_PHONE_SESSION = '1'
  await offline([...strict,...request],1,false)
  await offline([...outer,...request],1,false)
  writeFileSync(home+'/.config/slop/config.toml','[features]\nonepassword=true\nhome_assistant=false\n')
  await offline([...outer,...request],78,false)
} finally {
  server.close()
  rmSync(home,{recursive:true})
}
