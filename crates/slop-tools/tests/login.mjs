// A page tool and emulator against the same independent loopback account.
import assert from 'node:assert/strict'
import { execFile } from 'node:child_process'
import { randomInt, randomBytes } from 'node:crypto'
import { once } from 'node:events'
import * as fs from 'node:fs'
import { createServer } from 'node:http'
import { basename } from 'node:path'
import { promisify } from 'node:util'
import { fileURLToPath } from 'node:url'

const account = 'tester@example.test'
const other = 'other@example.test'
const origin = 'https://login.microsoftonline.com'
const exec = promisify(execFile)

function screen(s) {
  const name = s.test === 'mismatch' ? other : account
  const nodes = s.signed ? [['done','Done']] : [
    ['titleTextView','Sign in'], ['auth_message_text_view','Test&#10;' + name],
    ['auth_enter_correct_num_text_input',s.entered], ['positiveButton','Yes'],
  ]
  return '<?xml version="1.0"?><hierarchy>' + nodes.map(([id,text],i) =>
    '<node package="com.azure.authenticator" text="' + text + '" enabled="true" ' +
    'resource-id="com.azure.authenticator:id/' + id + '" bounds="[0,' + i*50 + '][50,' + (i+1)*50 + ']" />'
  ).join('') + '</hierarchy>'
}

function device(s, {args, input}) {
  assert.deepEqual(args.splice(0,2), ['-s','emulator-5554'])
  switch (args.join(' ')) {
    case 'emu avd name': return 'authenticator'
    case 'exec-out uiautomator dump /dev/tty': return screen(s)
    case 'shell dumpsys window InputMethod': return 'isVisible=false'
  }
  if (args.slice(0,3).join(' ') === 'shell input tap') {
    s.tapped = true
    if (args[4] === '175') s.signed = s.entered === s.number
    else assert.equal(args[4], '125')
  } else {
    assert.equal(args[0],'shell')
    assert.ok(args[1].startsWith('read '))
    s.entered = input
  }
  return ''
}

function reply(s, route, data) {
  if (route === '/device') return device(s,data)
  if (route === '/page') return {
    origin: s.test === 'foreign' ? 'https://wrong.example.test' : origin,
    account: s.test === 'other' ? other : account, path:'/test', field:true, number:s.number,
  }
  assert.equal(route, '/fill')
  s.submitted = true
  assert.equal(data.own, 'owned')
  assert.equal(data.steps.length,1)
  const [step] = data.steps
  assert.equal(step.fields.length,1)
  if (s.test === 'code' && step.origin === origin && step.path === '/test' && step.fields[0].value === s.code) {
    s.signed = true
    return {result:'BROWSER_LOGIN_SUBMITTED'}
  }
  return {result:'BROWSER_BLOCKED',phase:'preflight'}
}

async function tool(home, name, args) {
  assert.ok(!Object.keys(process.env).some(k => k.startsWith('BROWSER_LOGIN_')))
  async function request(route, data) {
    const url = fs.readFileSync(home+'/service','utf8') + route
    const response = await fetch(url,{method:'POST',body:JSON.stringify(data),signal:AbortSignal.timeout(3000)})
    return response.json()
  }
  if (name === 'adb') console.log(await request('/device',{args,input:fs.readFileSync(0,'utf8').trim()}))
  else if (args.includes('eval')) console.log('### Result\n'+JSON.stringify(JSON.stringify(await request('/page',{})))+'\n###')
  else if (basename(args[0]) === 'playwright-cli.js') {
    fs.appendFileSync(home+'/calls',args.slice(1).join(' ')+'\n')
    if (fs.existsSync(home+'/peer')) console.log('- keep:\n  - status: open\n- job: (attached)')
  } else {
    const data = JSON.parse(fs.readFileSync(0,'utf8'))
    assert.ok(['filled','fill'].includes(data.action))
    console.log(JSON.stringify(data.action === 'filled' ? {result:'EMPTY',address:origin+'/test'} : await request('/fill',data)))
  }
}

async function test(binary, home, state, runtime, server, s) {
  const profile = basename(runtime)
  const env = {PATH:home+':'+process.env.PATH,HOME:home,SLOPMEISTER_SESSION_WORKSPACE:process.cwd()}
  const invoke = args => exec(binary,args,{env,timeout:15000}).catch(e => e)
  fs.writeFileSync(home+'/service','http://127.0.0.1:'+server.address().port)
  fs.copyFileSync(fileURLToPath(import.meta.url),home+'/tool.mjs')
  for (const name of ['node','adb']) {
    fs.writeFileSync(home+'/'+name,'#!/bin/sh\nexec "$HOME/runtime" "$HOME/tool.mjs" '+name+' "$@"\n',{mode:0o700})
  }
  fs.symlinkSync(process.execPath,home+'/runtime')
  fs.mkdirSync(home+'/.local/share/slopmeister/playwright/node_modules/playwright-core',{recursive:true})
  fs.mkdirSync(runtime+'/sockets/browser',{recursive:true,mode:0o700})
  const socket = runtime+'/sockets/browser/test.sock'
  fs.writeFileSync(socket,'')
  const owner = state+'/owner.json'
  fs.writeFileSync(owner,JSON.stringify({profile,worktree:process.cwd(),own:'owned',mode:'playwright',filtered:true}),{mode:0o600})
  for (const test of ['other','foreign','expired','code','mismatch','match']) {
    Object.assign(s,{test,code:String(randomInt(100000,1000000)),number:String(randomInt(100,1000)),
      signed:false,tapped:false,submitted:false,entered:''})
    const action = ['match','mismatch'].includes(test) ? 'approve' : 'code'
    const ok = ['match','code'].includes(test)
    env.BROWSER_LOGIN_OTP = s.code
    const {stdout,stderr,code=0} = await invoke(['authenticator',action,state,'--account',account])
    for (const value of [s.number,s.code]) assert.ok(!(stdout+stderr).includes(value))
    assert.equal(code,ok ? 0 : 1,test)
    assert.equal(s.signed,ok,test)
    if (ok) assert.equal(JSON.parse(stdout).result,test === 'match' ? 'AUTHENTICATOR_APPROVED' : 'AUTHENTICATOR_CODE_ENTERED')
    assert.ok(!fs.readFileSync(owner,'utf8').includes(s.code))
    assert.equal(s.tapped,test === 'match')
    assert.equal(s.submitted,['code','expired'].includes(test))
  }
  fs.unlinkSync(socket)
  fs.writeFileSync(home+'/tmutil','#!/bin/sh\nexit 0\n',{mode:0o700})
  for (const peer of [false,true]) {
    if (peer) fs.writeFileSync(home+'/peer','')
    fs.writeFileSync(home+'/calls','')
    const result = await invoke(['browser','start','--profile',profile,'https://example.test/'])
    assert.equal(result.code,1)
    const log = fs.readFileSync(home+'/calls','utf8')
    assert.equal(log.includes('-s=keep open'),!peer)
    assert.ok(log.includes('list --all'))
    assert.equal(log.includes('-s=keep close'),!peer)
    assert.equal(JSON.parse(result.stdout).reason,'BROWSER_PAGE_NOT_REACHED')
  }
}

if (['node','adb'].includes(process.argv[2])) {
  await tool(process.env.HOME,process.argv[2],process.argv.slice(3))
} else {
  process.umask(0o077)
  const base = fs.realpathSync('/tmp')
  const pool = base+'/sm-browser-'+process.getuid()
  fs.mkdirSync(pool,{recursive:true,mode:0o700})
  assert.equal(fs.realpathSync(pool),pool)
  assert.equal(fs.statSync(pool).uid,process.getuid())
  assert.equal(fs.statSync(pool).mode & 0o077,0)
  const runtime = pool+'/qa-'+randomBytes(6).toString('hex')
  fs.mkdirSync(runtime,{mode:0o700})
  const home = fs.mkdtempSync(fs.realpathSync(process.env.HOME)+'/slop-login-')
  const state = fs.mkdtempSync(base+'/slopmeister-browser-')
  const s = {}
  const server = createServer(async (req,res) => {
    let body = ''
    for await (const chunk of req) body += chunk
    res.end(JSON.stringify(reply(s,req.url,JSON.parse(body))))
  })
  try {
    server.listen(0,'127.0.0.1')
    await once(server,'listening')
    await test(process.argv[2],home,state,runtime,server,s)
  } finally {
    server.close()
    for (const path of [runtime,home,state]) fs.rmSync(path,{recursive:true})
  }
}
