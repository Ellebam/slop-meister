// A page tool and emulator against the same independent loopback account.
import assert from 'node:assert/strict'
import { execFile, spawn } from 'node:child_process'
import { randomInt, randomBytes } from 'node:crypto'
import { once } from 'node:events'
import * as fs from 'node:fs'
import { createServer } from 'node:http'
import { connect, createServer as createSocket } from 'node:net'
import { basename, dirname } from 'node:path'
import { promisify } from 'node:util'
import { fileURLToPath } from 'node:url'

const account = 'tester@example.test'
const other = 'other@example.test'
const origin = 'https://login.microsoftonline.com'
const live = 'https://login.live.com'
const exec = promisify(execFile)
const ARTIFACTS = 'tmp/playwright-artifacts-test'

function screen(s) {
  const name = s.test === 'mismatch' ? other : account
  const request = [
    ['titleTextView','Sign in'], ['auth_message_text_view','Test&#10;' + name],
    ['auth_enter_correct_num_text_input',s.entered], ['positiveButton','Yes'],
  ]
  const nodes = s.signed ? [['done','Done']] : s.test === 'two' ? [...request,...request] : request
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
    case 'shell dumpsys window InputMethod': return s.test === 'covered'
      ? 'isVisible=true touchable region=SkRegion((0,150,50,200))' : 'isVisible=false'
  }
  if (args.slice(0,3).join(' ') === 'shell input tap') {
    s.tapped = true
    s.taps.push(args[4])
    if (args[4] !== '175') assert.equal(args[4], '125')
    else {
      s.presses++
      if (s.test === 'broken') return 'canary'
      s.signed = s.entered === s.number
    }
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
    origin: s.entered && s.moved || s.origin, path:'/test',
    elements: s.elements ?? {userDisplayName:account, idTxtBx_SAOTCC_OTC:'', idRichContext_DisplaySign:s.number},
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

// Runs the page script of the program itself against a page that has only these elements.
function look(script, {origin,path,elements}) {
  const document = {querySelector: list => {
    const id = list.split(', ').map(s => s.slice(1)).find(id => id in elements)
    return id === undefined ? null : {innerText:elements[id]}
  }}
  return new Function('location','document','return ('+script+')()')({origin,pathname:path},document)
}

async function tool(home, name, args) {
  assert.ok(!Object.keys(process.env).some(k => k.startsWith('BROWSER_LOGIN_')))
  const fault = fs.existsSync(home+'/failure') ? fs.readFileSync(home+'/failure','utf8') : ''
  async function request(route, data) {
    const url = fs.readFileSync(home+'/service','utf8') + route
    const response = await fetch(url,{method:'POST',body:JSON.stringify(data),signal:AbortSignal.timeout(60000)})
    return response.json()
  }
  if (name === 'adb') {
    const answer = await request('/device',{args,input:fs.readFileSync(0,'utf8').trim()})
    if (answer === 'canary') process.exitCode = 3
    console.log(answer)
  } else if (args.includes('eval')) console.log('### Result\n'+JSON.stringify(look(args.at(-1),await request('/page',{})))+'\n###')
  else if (basename(args[0]) === 'playwright-cli.js') {
    fs.appendFileSync(home+'/calls',args.slice(1).join(' ')+'\n')
    if (args[1] === '-s=keep') keeper(home,args[2])
    if (args.includes('open') && fault && !fault.startsWith('load:')) {
      fs.appendFileSync(home+'/launch',JSON.stringify([
        args.includes('--headed'), process.env.DISPLAY, process.env.WAYLAND_DISPLAY,
      ])+'\n')
      if (fault === 'crash' && !args.includes('--headed')) return
      process.stdout.write(Buffer.from([0xff]))
      console.log('### Open tabs\n- canary-title https://example.test/?key=canary\x1b[2J')
      console.error('profile /canary/path')
      if (fault === 'display') console.log('Missing X server or $DISPLAY')
      if (fault === 'crash') console.error('<process did exit: exitCode=null, signal=SIGTRAP>')
      if (fault === 'lock') console.error('Failed to create a ProcessSingleton for your profile directory')
      if (fault === 'overflow') process.stdout.write('x'.repeat(1024*1024))
      process.exitCode = fault === 'timeout' ? 124 : fault === 'invalid' ? 0 : 7
    }
    if (args.includes('close') && fault === 'lock') process.exitCode = 2
    if (args.includes('tab-list')) console.log('- 0: (current) canary-title')
    const job = '- job:\n  - status: open\n  - browser-type: chrome (attached)'
    if (fs.existsSync(home+'/peer')) console.log('- keep:\n  - status: open\n'+job)
    else if (fs.existsSync(home+'/idle')) console.log('- keep:\n  - status: open\n  - user-data-dir: /home (attached)')
    else if (fs.existsSync(home+'/lost')) console.log(job)
  } else {
    const data = JSON.parse(fs.readFileSync(0,'utf8'))
    const socket = connect(data.socket)
    await once(socket,'connect')
    socket.destroy()
    if (data.action === 'open') return console.log('{"target":"owned"}')
    if (data.action === 'close') {
      if (fault === 'slow') process.exitCode = 1
      return console.log(fault === 'slow' ? '' : '{"result":"CLOSED"}')
    }
    if (data.action === 'load') {
      assert.equal(data.own,'owned')
      if (fault === 'load:failed') process.exitCode = 1
      return console.log(JSON.stringify({result:fault === 'crash' ? 'LOADED' : fault.slice(5)}))
    }
    assert.ok(['filled','fill'].includes(data.action))
    console.log(JSON.stringify(data.action === 'filled' ? {result:'EMPTY',address:origin+'/test'} : await request('/fill',data)))
  }
}

// The keeper's page tool reads its script once, on open, and leaves a snapshot in its folder.
function keeper(home, action) {
  const files = () => ['.playwright-cli',ARTIFACTS].flatMap(name =>
    { try { return fs.readdirSync(name) } catch { return [] } })
  const {browser} = JSON.parse(fs.readFileSync('.playwright/cli.config.json'))
  fs.appendFileSync(home+'/keeper',JSON.stringify({action,files:files(),
    scripts:browser?.initPage.map(path => fs.readFileSync(path,'utf8'))})+'\n')
  fs.mkdirSync('.playwright-cli',{recursive:true})
  fs.writeFileSync('.playwright-cli/page-snapshot.yml','')
}

// What a killed keeper leaves, with entries that it did not make.
function leave(runtime) {
  const folders = ['.playwright-cli',ARTIFACTS].map(name => runtime+'/keeper/'+name)
  const target = runtime+'/target'
  fs.mkdirSync(target,{recursive:true})
  fs.writeFileSync(target+'/file','canary')
  for (const folder of folders) {
    fs.rmSync(folder,{recursive:true,force:true})
    // The page tool uses the umask of its user, so other users can have access.
    fs.mkdirSync(folder,{recursive:true})
    fs.chmodSync(folder,0o775)
    fs.writeFileSync(folder+'/canary-name','canary')
    fs.mkdirSync(folder+'/folder')
    fs.writeFileSync(folder+'/folder/file','canary')
    fs.linkSync(target+'/file',folder+'/canary-second-name')
    fs.symlinkSync(target+'/file',folder+'/link')
    fs.symlinkSync(target,folder+'/linked-folder')
  }
  return swept => {
    for (const folder of folders) {
      assert.deepEqual(fs.readdirSync(folder).sort(),
        [...swept ? [] : ['canary-name'],'canary-second-name','folder','link','linked-folder'])
      assert.equal(fs.readFileSync(folder+'/folder/file','utf8'),'canary')
    }
    assert.equal(fs.readFileSync(target+'/file','utf8'),'canary')
  }
}

// Close removes a state only when nothing of its browser answers.
async function gone(invoke, home, state, runtime, browser) {
  const owner = state+'/owner.json'
  const profile = home+'/.local/state/slopmeister/browsers/'+basename(runtime)
  const lock = profile+'/SingletonLock'
  const ended = spawn('true')
  await once(ended,'exit')
  const saved = fs.readFileSync(owner)
  const close = async (reason, stderr) => {
    const result = await invoke(['browser','close',state])
    const reply = JSON.parse(result.stdout)
    assert.equal(reply.reason ?? reply.result,reason)
    if (stderr) assert.match(result.stderr,stderr)
    assert.equal(fs.existsSync(owner),reason !== 'BROWSER_CLOSED')
  }
  fs.writeFileSync(home+'/failure','slow')
  await close('BROWSER_OPERATION_FAILED: do not retry submission')
  fs.unlinkSync(home+'/failure')
  // A socket that cannot be asked counts as live.
  const live = runtime+'/sockets/browser/test.sock'
  fs.chmodSync(live,0)
  await close('BROWSER_OPERATION_FAILED: do not retry submission')
  fs.chmodSync(live,0o700)
  // Keep the socket file as a killed keeper does. Node removes it on close.
  fs.renameSync(live,live+'.kept')
  browser.close()
  await once(browser,'close')
  fs.renameSync(live+'.kept',live)
  // No socket answers, but only Chrome's own lock proves that it has ended.
  await close('BROWSER_STATE_REFUSED',/No such file/)
  fs.mkdirSync(profile,{recursive:true,mode:0o700})
  fs.writeFileSync(home+'/peer','')
  const left = leave(runtime)
  await close('BROWSER_CONNECTION_LOST')
  left(false)
  fs.unlinkSync(home+'/peer')
  fs.symlinkSync('host-'+process.pid,lock)
  await close('BROWSER_CONNECTION_LOST',/SingletonLock/)
  fs.unlinkSync(lock)
  fs.symlinkSync('host-'+ended.pid,lock)
  fs.chmodSync(owner,0o664)
  await close('BROWSER_STATE_REFUSED',/owner\.json.*0664|0664.*owner\.json/)
  assert.equal(fs.statSync(owner).mode & 0o777,0o664)
  fs.chmodSync(owner,0o600)
  fs.mkdirSync(state+'/.tmpAb12Cd',{mode:0o700})
  // A failed removal keeps owner.json, so close can run again.
  fs.writeFileSync(state+'/.tmpAb12Cd/input.cjs','')
  fs.chmodSync(state+'/.tmpAb12Cd',0)
  await close('BROWSER_STATE_REFUSED',/\.tmpAb12Cd/)
  fs.chmodSync(state+'/.tmpAb12Cd',0o700)
  for (const name of ['foreign','.tmpAb12Cde','.tmp-notes']) {
    fs.writeFileSync(state+'/'+name,'canary')
    await close('BROWSER_STATE_REFUSED',/unknown entry/)
    assert.equal(fs.readFileSync(state+'/'+name,'utf8'),'canary')
    fs.unlinkSync(state+'/'+name)
  }
  fs.symlinkSync(home,state+'/.tmpLink00')
  await close('BROWSER_STATE_REFUSED',/unknown entry/)
  fs.unlinkSync(state+'/.tmpLink00')
  await close('BROWSER_CLOSED')
  left(true)
  assert.ok(!fs.existsSync(state))
  fs.mkdirSync(state,{mode:0o700})
  fs.writeFileSync(owner,saved,{mode:0o600})
  // A normal exit removes the lock.
  fs.unlinkSync(lock)
  await close('BROWSER_CLOSED')
  for (const argument of ['https://example.test/?key=canary',state+'?key=canary']) {
    const wrong = await invoke(['browser','close',argument])
    assert.equal(JSON.parse(wrong.stdout).reason,'BROWSER_STATE_REFUSED')
    assert.doesNotMatch(wrong.stderr,/canary|example/)
  }
  fs.mkdirSync(state,{mode:0o700})
  fs.writeFileSync(owner,saved,{mode:0o600})
}

async function test(binary, home, state, runtime, server, s) {
  const profile = basename(runtime)
  const env = {PATH:home+':'+process.env.PATH,HOME:home,SLOPMEISTER_SESSION_WORKSPACE:process.cwd()}
  const invoke = args => exec(binary,args,{env,timeout:60000}).catch(e => e)
  fs.writeFileSync(home+'/service','http://127.0.0.1:'+server.address().port)
  fs.copyFileSync(fileURLToPath(import.meta.url),home+'/tool.mjs')
  for (const name of ['node','adb']) {
    fs.writeFileSync(home+'/'+name,'#!/bin/sh\nexec "$HOME/runtime" "$HOME/tool.mjs" '+name+' "$@"\n',{mode:0o700})
  }
  fs.symlinkSync(process.execPath,home+'/runtime')
  fs.mkdirSync(home+'/.local/share/slopmeister/playwright/node_modules/playwright-core',{recursive:true})
  fs.mkdirSync(runtime+'/sockets/browser',{recursive:true,mode:0o700})
  const socket = runtime+'/sockets/browser/test.sock'
  s.browser = createSocket().listen(socket)
  await once(s.browser,'listening')
  const owner = state+'/owner.json'
  fs.writeFileSync(owner,JSON.stringify({profile,worktree:process.cwd(),own:'owned',mode:'playwright',filtered:true}),{mode:0o600})
  for (const test of ['other','foreign','expired','code','mismatch','broken','match']) {
    Object.assign(s,{test,code:String(randomInt(100000,1000000)),number:String(randomInt(100,1000)),
      signed:false,tapped:false,presses:0,submitted:false,entered:'',taps:[],
      origin: test === 'foreign' ? 'https://wrong.example.test' : origin,
      elements: test === 'other' ? {userDisplayName:other, idTxtBx_SAOTCC_OTC:''} : undefined})
    const action = ['match','mismatch','broken'].includes(test) ? 'approve' : 'code'
    const ok = ['match','code'].includes(test)
    env.BROWSER_LOGIN_OTP = s.code
    const {stdout,stderr,code=0} = await invoke(['authenticator',action,state,'--account',account])
    for (const value of [s.number,s.code]) assert.ok(!(stdout+stderr).includes(value))
    assert.equal(code,ok ? 0 : 1,test)
    assert.equal(s.signed,ok,test)
    if (ok) assert.equal(JSON.parse(stdout).result,test === 'match' ? 'AUTHENTICATOR_APPROVED' : 'AUTHENTICATOR_CODE_ENTERED')
    assert.ok(!fs.readFileSync(owner,'utf8').includes(s.code))
    if (test === 'broken') {
      assert.equal(JSON.parse(stdout).result,'AUTHENTICATOR_UNCONFIRMED')
      assert.equal(stderr,'Phone helper: ended with exit status: 3\n')
    }
    assert.equal(s.tapped,['match','broken'].includes(test))
    assert.equal(s.presses,s.tapped ? 1 : 0)
    assert.equal(s.submitted,['code','expired'].includes(test))
  }
  // One more host with its own elements. Every refusal comes before YES, which is at 175.
  const page = number => ({userDisplayName:account, displaySign:number})
  const none = 'AUTHENTICATOR_NO_MATCH_NUMBER'
  for (const [test,result,change] of [
    ['match','AUTHENTICATOR_APPROVED',{}],
    ['subdomain',none,{origin:'https://account.live.com'}],
    ['deeper',none,{origin:'https://a.login.live.com'}],
    ['longer',none,{origin:'https://login.live.com.example.org'}],
    ['plain',none,{origin:'http://login.live.com'}],
    ['port',none,{origin:'https://login.live.com:8443'}],
    ['wrong','AUTHENTICATOR_WRONG_ACCOUNT',{elements:{userDisplayName:other,displaySign:'42'}}],
    ['nobody','AUTHENTICATOR_WRONG_ACCOUNT',{elements:{displaySign:'42'}}],
    ['numberless',none,{elements:{userDisplayName:account}}],
    ['worknames',none,{elements:{userDisplayName:account,idRichContext_DisplaySign:'42'}}],
    ['livenames',none,{origin,elements:page('42')}],
    ['mismatch','AUTHENTICATOR_WRONG_ACCOUNT',{}],
    ['two','AUTHENTICATOR_NO_PROMPT',{}],
    ['moved',none,{moved:origin,elements:{...page('42'),idRichContext_DisplaySign:'42'},number:'42'}],
    ['covered','AUTHENTICATOR_KEYBOARD_COVERS',{}],
    ['code','AUTHENTICATOR_NO_CODE_PAGE',{elements:{...page('42'),idTxtBx_SAOTCC_OTC:''}}],
  ]) {
    const number = String(randomInt(10,100))
    Object.assign(s,{test,number,origin:live,elements:page(number),moved:undefined,
      signed:false,tapped:false,submitted:false,entered:'',taps:[],...change})
    const {stdout,stderr} = await invoke(['authenticator',test === 'code' ? 'code' : 'approve',state,'--account',account])
    assert.deepEqual(JSON.parse(stdout),{result},test)
    assert.ok(!stderr.includes(account),test)
    assert.equal(s.signed,test === 'match',test)
    assert.deepEqual(s.taps,{match:['125','175'],moved:['125'],covered:['125']}[test] ?? [],test)
    assert.equal(s.submitted,false,test)
  }
  await gone(invoke,home,state,runtime,s.browser)
  fs.writeFileSync(home+'/tmutil','#!/bin/sh\nexit 0\n',{mode:0o700})
  const start = ['browser','start','--profile',profile,'https://example.test/']
  const config = runtime+'/keeper/.playwright/cli.config.json'
  fs.mkdirSync(dirname(config),{recursive:true,mode:0o700})
  fs.rmSync(config,{force:true})
  const linkTarget = runtime+'/linkTarget'
  fs.writeFileSync(linkTarget,'canary')
  for (const generated of [config,runtime+'/keeper/keeper.cjs'])
  for (const [link,mode] of [[fs.symlinkSync,0o644],[fs.linkSync,0o644],[fs.linkSync,0o600]]) {
    fs.chmodSync(linkTarget,mode)
    fs.rmSync(generated,{force:true})
    link(linkTarget,generated)
    const refused = await invoke(start)
    assert.equal(JSON.parse(refused.stdout).reason,'BROWSER_STATE_REFUSED')
    assert.match(refused.stderr,/link/)
    assert.ok(refused.stderr.includes(generated),refused.stderr)
    assert.equal(fs.statSync(linkTarget).mode & 0o777,mode)
    assert.equal(fs.readFileSync(linkTarget,'utf8'),'canary')
    fs.unlinkSync(generated)
  }
  fs.writeFileSync(config,'canary')
  fs.chmodSync(config,0o666)
  fs.writeFileSync(home+'/failure','unknown')
  const recovered = await invoke(start)
  assert.match(recovered.stderr,/Playwright open/)
  assert.equal(fs.statSync(config).mode & 0o777,0o600)
  assert.deepEqual(JSON.parse(fs.readFileSync(config)),{console:{level:'none'}})
  assert.deepEqual(JSON.parse(fs.readFileSync(home+'/launch','utf8')), [process.platform !== 'linux',null,null])
  env.DISPLAY = ':99'
  env.WAYLAND_DISPLAY = 'wayland-test'
  const launches = () => fs.readFileSync(home+'/launch','utf8').trim().split('\n').map(line => JSON.parse(line))
  const headed = [true,':99','wayland-test'], headless = [false,null,null]
  for (const [fault,diagnosis] of [
    ['display',/cannot open the display/], ['timeout',/timed out.*124/], ['invalid',/UTF-8/],
    ['unknown',/exit.*7/], ['overflow',/output limit/], ['lock',/profile.*lock/i],
  ]) {
    fs.writeFileSync(home+'/failure',fault)
    fs.writeFileSync(home+'/launch','')
    const {code,stdout,stderr} = await invoke(start)
    assert.equal(code,1)
    assert.equal(JSON.parse(stdout).reason,'BROWSER_PAGE_TOOL_FAILED: the page outcome is unknown')
    assert.match(stderr,/Playwright open/)
    assert.match(stderr,diagnosis)
    const fallback = process.platform === 'linux' && fault === 'display'
    assert.deepEqual(launches(),fallback ? [headed,headless] : [headed])
    assert.equal(stderr.includes('retrying headless'),fallback)
    if (fault === 'lock') assert.match(stderr,/cleanup/)
    assert.equal(stderr.includes('--private-display'),process.platform === 'linux' && fault === 'timeout')
    assert.doesNotMatch(stdout+stderr,/canary|\x1b|\ufffd|example\.test/)
  }
  fs.writeFileSync(home+'/failure','timeout')
  fs.writeFileSync(home+'/launch','')
  const hidden = await invoke([...start.slice(0,-1),'--private-display',start.at(-1)])
  assert.equal(hidden.code,1)
  assert.deepEqual(launches(),[headless])
  assert.match(hidden.stderr,/timed out.*124/)
  assert.doesNotMatch(hidden.stderr,/--private-display/)
  fs.unlinkSync(home+'/failure')
  const source = fs.readFileSync('assets/browser/keeper.cjs','utf8')
  // In the last case the page tool lost its keeper, but a job is still attached to the browser.
  for (const peer of ['none','idle','peer','lost']) {
    const attached = ['peer','lost'].includes(peer)
    if (peer !== 'none') fs.writeFileSync(home+'/'+peer,'')
    fs.writeFileSync(home+'/calls','')
    fs.writeFileSync(home+'/keeper','')
    const left = leave(runtime)
    const result = await invoke(start)
    assert.equal(result.code,1)
    const log = fs.readFileSync(home+'/calls','utf8')
    assert.equal(log.includes('-s=keep open'),['none','lost'].includes(peer))
    assert.ok(log.includes('list --all'))
    assert.equal(log.includes('-s=keep close'),!attached)
    assert.equal(JSON.parse(result.stdout).reason,'BROWSER_PAGE_NOT_REACHED')
    assert.match(result.stderr,/socket/)
    // An attached job keeps every file. Otherwise the copies are gone before the browser is used.
    if (peer === 'lost') fs.unlinkSync(runtime+'/keeper/.playwright-cli/page-snapshot.yml')
    left(!attached)
    const seen = fs.readFileSync(home+'/keeper','utf8').split('\n').filter(Boolean).map(line => JSON.parse(line))
    assert.deepEqual(seen.map(call => call.action),{none:['open','close'],idle:['close'],peer:[],lost:['open']}[peer])
    for (const call of seen) {
      assert.equal(call.files.includes('canary-name'),attached)
      assert.deepEqual(call.scripts,call.action === 'open' ? [source] : undefined)
    }
    fs.rmSync(home+'/'+peer,{force:true})
  }
  // A linked folder is never opened, and the page tool would write through it, so it refuses a start.
  // Other files that stay stop no start. No name of a page is shown.
  for (const [name,mode] of [['.playwright-cli'],['.playwright-cli',0o300],[ARTIFACTS,0o500]]) {
    leave(runtime)
    const folder = runtime+'/keeper/'+name, linked = !mode
    if (linked) {
      fs.rmSync(folder,{recursive:true})
      fs.symlinkSync(runtime+'/target',folder)
    } else fs.chmodSync(folder,mode)
    fs.writeFileSync(home+'/calls','')
    const {stdout,stderr} = await invoke(start)
    assert.equal(fs.readFileSync(home+'/calls','utf8').includes('-s=keep open'),!linked)
    if (linked) fs.unlinkSync(folder)
    else fs.chmodSync(folder,0o700)
    assert.equal(JSON.parse(stdout).reason,linked ? 'BROWSER_STATE_REFUSED' : 'BROWSER_PAGE_NOT_REACHED')
    assert.deepEqual(fs.readdirSync(runtime+'/target'),['file'])
    assert.ok(stderr.includes(`files are left in "${folder}"`),stderr)
    assert.doesNotMatch(stderr,/canary/)
    assert.equal(fs.readFileSync(runtime+'/target/file','utf8'),'canary')
  }
  // A killed keeper leaves this socket file, and the new browser listens beside it.
  assert.ok(fs.existsSync(socket))
  s.browser = createSocket().listen(dirname(socket)+'/new.sock')
  await once(s.browser,'listening')
  if (process.platform === 'linux') {
    fs.writeFileSync(home+'/launch','')
    fs.writeFileSync(home+'/failure','crash')
    const {stdout,stderr} = await invoke(start)
    const ready = JSON.parse(stdout)
    assert.equal(ready.result,'BROWSER_READY')
    assert.deepEqual(launches(),[headed,headless])
    assert.match(stderr,/SIGTRAP.*retrying headless/)
    assert.match(stderr,/display without a screen.*--private-display/)
    assert.doesNotMatch(stdout+stderr,/canary|\x1b/)
    const left = leave(runtime)
    const closed = await invoke(['browser','close',ready.state])
    assert.equal(JSON.parse(closed.stdout).result,'BROWSER_CLOSED')
    left(true)
    assert.ok(!fs.existsSync(ready.state))
  }
  for (const [result,diagnosis,peer=false] of [
    ['PAGE_LOST',/tab.*closed/i],
    ['net::ERR_CANARY\x1b[2J?key=canary',/navigation failed/],
    ['failed',/load.*helper/],
    ['net::ERR_SSL_CLIENT_AUTH_CERT_NEEDED',/net::ERR_SSL_CLIENT_AUTH_CERT_NEEDED/],
    ['net::ERR_BAD_SSL_CLIENT_AUTH_CERT',/net::ERR_BAD_SSL_CLIENT_AUTH_CERT/],
    ['net::ERR_CERT_REVOKED',/net::ERR_CERT_REVOKED/],
    ['net::ERR_ADDRESS_UNREACHABLE',/net::ERR_ADDRESS_UNREACHABLE/],
    ['net::ERR_UNSAFE_PORT',/net::ERR_UNSAFE_PORT/,true],
  ]) {
    if (peer) fs.writeFileSync(home+'/peer','')
    fs.writeFileSync(home+'/failure','load:'+result)
    fs.writeFileSync(home+'/calls','')
    const {code,stdout,stderr} = await invoke(start)
    assert.equal(code,1)
    assert.match(stderr,diagnosis)
    assert.doesNotMatch(stdout+stderr,/canary|\x1b|example\.test/i)
    assert.equal(JSON.parse(stdout).reason,result === 'failed'
      ? 'BROWSER_OPERATION_FAILED: do not retry submission' : 'BROWSER_PAGE_NOT_REACHED')
    const log = fs.readFileSync(home+'/calls','utf8')
    assert.match(log,/attach keep/)
    assert.match(log,/list --all/)
    assert.equal(log.includes('-s=keep close'),!peer)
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
    s.browser?.close()
    for (const path of [runtime,home,state]) fs.rmSync(path,{recursive:true,force:true})
  }
}
