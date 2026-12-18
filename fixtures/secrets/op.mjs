// Exercise the installed alias against a private provider and approval recorder.
import assert from 'node:assert/strict'
import { execFile } from 'node:child_process'
import { once } from 'node:events'
import { existsSync, mkdirSync, mkdtempSync, realpathSync, rmSync, symlinkSync, writeFileSync } from 'node:fs'
import { createServer } from 'node:http'
import { tmpdir } from 'node:os'
import { promisify } from 'node:util'

const run = promisify(execFile)
const home = realpathSync(mkdtempSync(tmpdir() + '/slop-approval-'))
const cli = home + '/bin/op'
const env = {
  HOME: home, PATH: home + '/bin:' + home + '/real:/usr/bin:/bin',
  SLOPMEISTER_SECRET_BROKER: '1', SLOPMEISTER_PHONE_SESSION: '1',
  XDG_RUNTIME_DIR: home, TMPDIR: 'child root', OP_CONNECT_TOKEN: 'hidden-marker',
}
let questions, reads, receipt, verdict
const server = createServer(async (req, res) => {
  if (req.method === 'POST') {
    let body = ''
    for await (const chunk of req) body += chunk
    questions.push(JSON.parse(body))
    res.end(JSON.stringify({ accepted: receipt }))
  } else {
    reads.push(req.headers.authorization === 'Bearer inert')
    res.end(JSON.stringify({ attributes: { decisions: { [questions.at(-1).id]: verdict } } }))
  }
})

function setup() {
  const put = (name, data, mode = 0o600) => writeFileSync(home + '/' + name, data, { mode })
  for (const dir of ['bin','real','.config/slop','.config/slopmeister/op']) {
    mkdirSync(home + '/' + dir, { recursive: true, mode: 0o700 })
  }
  symlinkSync(process.argv[2], cli)
  put('real/op', '#!/bin/sh\n' + String.raw`set -eu
touch "$HOME/call"
test "$TMPDIR" = "$XDG_RUNTIME_DIR"
if test "$1" = item; then
  echo '[{"vault":{"id":"a","name":"First"},"id":"x","title":"Entry",
         "category":"Login","notes":"hidden-marker"}]'
  exit
fi
test "$1" = run
shift
while test "$1" != --; do shift; done
shift
exec "$@"
`, 0o700)
  put('.config/slop/config.toml', '[features]\nonepassword=true\nhome_assistant=true\n')
  const dir = '.config/slopmeister/op/'
  put(dir + 'tiers.json', '{"tier-one":[{"name":"First"}],"tier-two":[{"name":"Other"}]}')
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
const messages = new Map()
async function exercise(args, code = 1, called = false, accepted = true) {
  questions = []
  reads = []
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
  assert.deepEqual(reads, accepted ? [true] : [])
  const [question] = questions
  assert.equal(question.id.length,32)
  assert.match(question.message,/Verify access/)
  assert.ok(!JSON.stringify(question).includes('hidden-marker'))
  const key = JSON.stringify(args)
  if (messages.has(key)) assert.equal(messages.get(key),question.message)
  messages.set(key,question.message)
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
} finally {
  server.close()
  rmSync(home,{recursive:true})
}
