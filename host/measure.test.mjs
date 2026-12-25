import test from 'node:test'
import assert from 'node:assert/strict'
import { mkdtempSync, mkdirSync, writeFileSync, rmSync, realpathSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { spawnSync } from 'node:child_process'

test('measure pairs events on each host and never prints private source fields', t => {
  const home = realpathSync(mkdtempSync(join(tmpdir(), 'measure-')))
  t.after(() => rmSync(home, { recursive: true }))
  function write(path, text) {
    mkdirSync(join(home, path, '..'), { recursive: true })
    writeFileSync(join(home, path), text, { mode: 0o700 })
  }
  write('.ssh/slopmeister-remote.conf', 'Host peer -oProxyCommand=x\n')
  write('ssh', '#!/bin/sh\nexport HOME="$HOME/peer"\nexec node --input-type=module -\n')
  const cwd = home + '/repo/.worktrees/shop-private'
  const stamp = seconds => new Date(Date.UTC(2026, 0, 1, 0, 0, seconds)).toISOString()
  const rows = []
  function add(seconds, type, message) {
    rows.push(JSON.stringify({ cwd, timestamp: stamp(seconds), type, message }))
  }
  add(0, 'user', { content: 'Mode: spine\nprivate' })
  const usage = { input_tokens: 3, cache_creation_input_tokens: 4, cache_read_input_tokens: 5 }
  add(2, 'assistant', { id: 'm', usage, stop_reason: 'end_turn' })
  add(62, 'user', { content: 'private' })
  function call(time, command, content, is_error = false) {
    add(time - 1, 'assistant', { id: 'm', usage, content: [
      { type: 'tool_use', name: 'Bash', id: time, input: { command } }
    ] })
    add(time, 'user', { content: [{ type: 'tool_result', tool_use_id: time, content, is_error }] })
  }
  call(90, 'task check', '', true)
  call(100, 'slop deliver', '{"pushed":true}')
  call(120, 'task check > check.log 2>&1', '')
  call(150, 'slop deliver', '{"pushed":false}')
  call(180, 'cd /repo && ikarus deliver', '{"pushed":true}')
  add(3779, 'assistant', { content: 'private' })
  add(86400, 'assistant', { content: 'private' })
  write('.claude/projects/project/log.jsonl', rows.join('\n') + '\n')
  write('repo/.git/slopmeister-config/reviews/shop-private-diff.json', '{}')
  write('repo/.git/slopmeister-config/reviews/shop-private-diff.round-1.json', '{}')
  write('repo/.git/slopmeister-config/reviews/shop-private-diff-agy.json', '{}')
  const pr = { headRefName: 'shop-private', number: 1, createdAt: stamp(4200), mergedAt: stamp(5000) }
  // The repository was org/old. A search for the old name finds nothing and names no error.
  const forge = answer => write('gh', '#!/bin/sh\ncase "$*" in\n' +
    '"api repos/org/old "*|"api repos/Org/Old "*|"api repos/org/repo "*) echo org/repo;;\n"api repos/"*) echo org/other;;\n' +
    '*"--repo org/repo "*) ' + answer + ';;\n*) echo "[]";;\nesac\n')
  const origin = url => write('repo/.git/config', '[remote "origin"]\n\turl = ' + url + '\n')
  forge("echo '" + JSON.stringify([pr]) + "'")
  origin('git@github.com:org/repo.git')
  mkdirSync(join(home, '.codex/sessions'), { recursive: true })
  mkdirSync(join(home, 'peer/.claude/projects'), { recursive: true })
  const records = [
    ['session_meta', { cwd: '/repo/.worktrees/shop-other' }],
    ['response_item', { role: 'user', content: [{ text: 'Mode: freeform' }] }],
    ['response_item', { type: 'function_call' }],
    ['event_msg', { type: 'token_count', info: { total_token_usage: { input_tokens: 42 } } }]
  ].map(([type, payload], n) => JSON.stringify({ type, payload, timestamp: stamp(n * 2) }))
  // A live session can be in the middle of its last line.
  write('peer/.codex/sessions/2026/01/01/log.jsonl', records.join('\n') + '\n{"type":')
  const run = (args = '2026-01-01 2026-01-02 peer shop=org/repo') =>
    spawnSync('task', ['measure', '--', ...args.split(' ')], {
      encoding: 'utf8', env: { HOME: home, PATH: home + ':' + process.env.PATH }
    })
  const result = run()
  assert.equal(result.status, 0, result.stderr)
  assert.doesNotMatch(result.stdout + result.stderr, /private/)
  const report = JSON.parse(result.stdout)
  assert.equal(report.peer.unread, 0)
  const local = report.local.shop
  assert.equal(local.first_s, 2)
  assert.equal(local.input, 12)
  assert.equal(local.green_push_min, 1)
  assert.equal(local.pushes, 1)
  assert.equal(local.stall_h, 1)
  assert.equal(local.wait_h, 0.02)
  assert.equal(local.diff_per_pr, 2)
  assert.equal(local.pr_min, 70)
  assert.equal(report.peer.shop.input, 42)
  assert.equal(report.peer.shop.merges, 0)
  assert.equal(report.both.shop.merges_day, 1)
  assert.equal(report.both.shop.first_s, 3)
  // A review with a result counts from the cost record, in the interval and for this task only.
  const review = { kind: 'review', task: 'shop-private', mode: 'diff', verdict: 'failed', start: Date.parse(stamp(90)) / 1000 }
  const cost = '.local/state/slop/cost.jsonl'
  write(cost, 'broken\nnull\n' + [review, review, review, { ...review, verdict: null }, { ...review, mode: 'plan' },
    { ...review, task: 'shop-other' }, { ...review, start: review.start - 86400 }].map(r => JSON.stringify(r)).join('\n') + '\n')
  const counted = JSON.parse(run().stdout).local
  assert.equal(counted.shop.diff_per_pr, 3)
  assert.equal(counted.unread, 2)
  rmSync(join(home, cost))
  // The old and the new name count the same, for the argument and for the address of the checkout.
  for (const url of ['git@github.com:org/repo.git', 'https://github.com/org/old', 'ssh://git@github.com/Org/Old.git']) {
    origin(url)
    for (const name of ['org/repo', 'org/old'])
      assert.deepEqual(JSON.parse(run('2026-01-01 2026-01-02 peer shop=' + name).stdout), report, url + ' ' + name)
  }
  // Two names of one repository would count each delivery twice.
  assert.equal(JSON.parse(run('2026-01-01 2026-01-02 peer shop=org/repo=org/old').stdout).both.shop.merges, null)
  // The folder is still called repo, but its address names another repository or another forge.
  for (const url of ['git@github.com:org/fork.git', 'git@gitlab.com:org/repo.git']) {
    origin(url)
    const other = JSON.parse(run().stdout)
    assert.equal(other.local.shop.pr_n, 0, url)
    assert.equal(other.both.shop.merges, 1, url)
  }
  assert.notEqual(run('2026-01-01 2026-01-01 peer shop').status, 0)
  assert.notEqual(run('2026-01-01 2026-01-02 -oProxyCommand=x shop').status, 0)
  write('gh', '#!/bin/sh\necho private >&2\nexit 1\n')
  const missing = run()
  assert.doesNotMatch(missing.stdout + missing.stderr, /private/)
  assert.equal(JSON.parse(missing.stdout).both.shop.merges, null)
  write('ssh', '#!/bin/sh\necho private >&2\necho \'[0,[[["private"]],[]]]\'\n')
  const bad = run()
  assert.doesNotMatch(bad.stdout + bad.stderr, /private/)
  assert.equal(JSON.parse(bad.stdout).peer, null)
  write('ssh', '#!/bin/sh\necho \'[0,[[[1,1,1,1,1,1,[null]]],[null]]]\'\n')
  assert.equal(JSON.parse(run().stdout).peer, null)
})
