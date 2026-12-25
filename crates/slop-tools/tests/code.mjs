// One fill over three pages. The code arrives through the real `ikarus browser code` while it waits.
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { randomInt } from 'node:crypto'
import { once } from 'node:events'
import * as fs from 'node:fs'
import { createRequire } from 'node:module'

const { operate, pageStep } = createRequire(import.meta.url)('../../../assets/browser/input.cjs')
const binary = process.argv[2]
const origin = 'https://login.example.test'
const names = ['user', 'code', 'password']
const digits = length => String(randomInt(10 ** (length - 1), 10 ** length))

async function hand(state, text) {
  const env = {HOME: state, PATH: process.env.PATH, SLOPMEISTER_SESSION_WORKSPACE: process.cwd()}
  const child = spawn(binary, ['browser', 'code', state], {env, stdio: ['pipe', 'pipe', 'inherit']})
  // Without a waiting fill the program ends before it reads its input.
  let unread
  child.stdin.on('error', error => { unread = error })
  child.stdin.end(text)
  let out = ''
  child.stdout.on('data', chunk => { out += chunk })
  const [status] = await once(child, 'close')
  assert.ok(!text.trim() || !out.includes(text.trim()))
  const {result, reason, since} = JSON.parse(out)
  assert.ok(!unread || (unread.code === 'EPIPE' && status === 1 && reason === 'BROWSER_CODE_NOT_WAITING'), unread)
  assert.equal(status, result === 'BROWSER_BLOCKED' ? 1 : 0)
  if (since) assert.ok(Math.abs(Date.now() - Date.parse(since)) < 60000)
  return reason ?? (since ? result + ' since' : result)
}

// The real page check runs against these controls.
globalThis.HTMLInputElement = class { set value(_) {} }
const control = maxLength => ({nodeName: 'INPUT', type: 'text', maxLength, matches: () => false, contains: () => true,
  checkVisibility: () => true, getBoundingClientRect: () => ({x: 0, y: 0, width: 2, height: 2})})

// Each page answers as a browser would, and the shown page changes only after a click.
function site(boxes, max) {
  const s = {shown: 0, typed: {}, closed: undefined}
  const document = index => ({evaluate: async (_, step) => {
    if (step.mode === 'form-action') return ''
    if (step.mode === 'clear') return 'CLEARED'
    if (s.shown !== index || step.path !== '/' + names[index]) return 'WRONG_DESTINATION'
    if (step.mode === 'check') {
      if (step.path !== '/code') return 'READY'
      const controls = new Map([...step.fields.map(f => f.selector), step.submit].map(name => [name, control(max)]))
      globalThis.location = {origin, pathname: step.path}
      globalThis.document = {elementFromPoint: () => ({}),
        querySelectorAll: name => controls.has(name) ? [controls.get(name)] : []}
      return pageStep(null, step)
    }
    if (step.mode === 'fill') { s.typed[names[index]] = step.fields.map(f => f.value); return 'FIELDS_VERIFIED' }
    s.shown++
    return 'SUBMITTED'
  }})
  const page = {
    url: () => origin + '/' + names[s.shown], mainFrame: () => page, off() {},
    on(event, listener) { if (event === 'close') s.closed = listener },
    evaluateHandle: async () => document(s.shown),
  }
  const step = (name, fields) => ({origin, path: '/' + name, submit: 'button', fields})
  const steps = [
    step('user', [{selector: '#user', types: ['text', 'email'], value: 'tester'}]),
    {...step('code', Array.from({length: boxes}, (_, i) => ({selector: '#c' + i, types: ['text', 'tel', 'number', 'password'], value: ''}))), mail: true},
    step('password', [{selector: '#password', types: ['password'], value: 'fixture'}]),
  ]
  return {s, page, steps}
}

async function run(boxes, max, wait, act) {
  const state = fs.mkdtempSync(fs.realpathSync('/tmp') + '/slopmeister-browser-')
  const work = state + '/.tmptest01'
  fs.mkdirSync(work)
  fs.writeFileSync(work + '/mail', '')
  fs.writeFileSync(state + '/owner.json', JSON.stringify({profile: 'test', worktree: process.cwd(),
    own: 'owned', mode: 'playwright', filtered: true}), {mode: 0o600})
  const {s, page, steps} = site(boxes, max)
  try {
    assert.equal(await hand(state, digits(6)), 'BROWSER_CODE_NOT_WAITING')
    // A snapshot could hold the code and a second fill could take it, so both stay closed before the wait too.
    const env = {HOME: state, PATH: process.env.PATH, SLOPMEISTER_SESSION_WORKSPACE: process.cwd()}
    for (const args of [['run', state, 'snapshot'], ['fill', state, '--step', '{}']]) {
      const other = spawn(binary, ['browser', ...args], {env})
      assert.match(String((await once(other.stdout, 'data'))[0]), /BROWSER_CODE_WAITING/)
    }
    const fill = operate([page], {action: 'fill', steps, code: {folder: work, wait, parent: process.ppid}})
    while (!fs.existsSync(work + '/code.sock')) {
      assert.ok(await Promise.race([fill.then(() => false), new Promise(r => setTimeout(r, 20, true))]), 'no wait')
    }
    assert.equal(await hand(state, ''), 'BROWSER_CODE_WAITING since')
    await act(state, s, fill)
    return {s, result: await fill}
  } finally { fs.rmSync(state, {recursive: true}) }
}

// A code that is longer than its field or does not fit the boxes is refused, and the wait goes on.
for (const [boxes, max, length] of [[1, 6, 6], [6, 1, 6], [1, -1, 8]]) {
  const code = digits(length)
  const {s, result} = await run(boxes, max, 60000, async (state, s) => {
    for (const wrong of ['12345', 'Your code is ' + code, 'op://a/b/c', ...length === 6 ? [digits(8)] : []])
      assert.equal(await hand(state, wrong), 'BROWSER_OTP_REFUSED')
    assert.equal(s.typed.code, undefined)
    assert.equal(await hand(state, code + '\n'), 'BROWSER_CODE_ACCEPTED')
    assert.equal(await hand(state, code), 'BROWSER_CODE_NOT_WAITING')
  })
  assert.equal(result.result, 'BROWSER_LOGIN_SUBMITTED')
  assert.deepEqual(s.typed, {user: ['tester'], code: boxes === 1 ? [code] : [...code], password: ['fixture']})
}
for (const [wait, act, reason] of [
  // No code came, and one that comes afterwards is too late.
  [300, async (state, _, fill) => { await fill; assert.equal(await hand(state, digits(6)), 'BROWSER_CODE_NOT_WAITING') },
    'BROWSER_CODE_TIMEOUT'],
  [60000, async (_, s) => s.closed(), 'PAGE_LOST'],
]) {
  const {s, result} = await run(1, -1, wait, act)
  assert.deepEqual([result.result, result.phase, result.step, result.reason], ['BROWSER_BLOCKED', 'code', 1, reason])
  assert.deepEqual(s.typed, {user: ['tester']})
}
{
  // One box of a split page takes no whole code, so nothing waits for one.
  const {s, page, steps: [, step]} = site(1, 1)
  s.shown = 1
  const result = await operate([page], {action: 'fill', steps: [step]})
  assert.deepEqual([result.reason, s.typed.code], ['CODE_TOO_LONG', undefined])
}
// The same rule for a code that is known before the fill.
for (const [max, reason] of [[6, 'CODE_TOO_LONG'], [8, undefined]]) {
  const {s, page, steps: [, step]} = site(1, max)
  s.shown = 1
  step.fields[0] = {...step.fields[0], types: ['text', 'tel', 'number', 'password'], value: digits(8)}
  const result = await operate([page], {action: 'fill', steps: [{...step, mail: undefined}]})
  assert.equal(result.reason, reason)
  assert.ok(!JSON.stringify(result).includes(step.fields[0].value))
  assert.equal(Boolean(s.typed.code), !reason)
}
process.exit()
