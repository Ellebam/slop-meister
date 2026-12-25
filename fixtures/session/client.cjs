// Only emit a confirming transcript after checking the actual client arguments and policy.
const assert = require('node:assert/strict')
const fs = require('node:fs')
const path = require('node:path')
const {pathToFileURL} = require('node:url')
const ws = process.cwd()
const {HOME, TEST_TOOL, PLOT_SESSION_STATE_DIR: base} = process.env
const id = '00000000-0000-4000-8000-000000000002'
const args = process.argv.slice(2)
const imported = () => fs.readFileSync(HOME+'/imported','utf8')
// The session that holds the kickoff, which can be another one than the launch made.
const used = () => process.env.TEST_OTHER ? id : imported()
if (args[0] === '--help') {
  console.log(process.env.TEST_OLD_CLIENT === 'old' ? '  --auto' : '  --standalone  Run with a private server')
  process.exit(process.env.TEST_OLD_CLIENT === 'broken' ? 1 : 0)
}
const text = fs.readFileSync(base+'/'+path.basename(ws)+'.md','utf8').trimEnd()
if (args[0] === 'session' && args[1] === 'import') {
  assert.equal(args.at(-1),'--standalone')
  assert.ok(process.env.OPENCODE_CONFIG_CONTENT)
  const {info,messages} = JSON.parse(fs.readFileSync(args[2],'utf8'))
  assert.deepEqual(info.model,{id:'model',providerID:'fixture'})
  assert.equal(info.location.directory,ws)
  assert.deepEqual(messages,[])
  assert.match(info.id,/^ses_[0-9a-f]{32}$/)
  if (process.env.TEST_NO_IMPORT) process.exit(1)
  fs.writeFileSync(HOME+'/imported',info.id)
} else if (args[0] === 'session') {
  assert.deepEqual([args[1],args[3]],['export','--standalone'])
  const late = process.env.TEST_LATE && !fs.existsSync(HOME+'/looked')
  if (late) fs.writeFileSync(HOME+'/looked','')
  const directory = process.env.TEST_FOREIGN ? HOME : ws
  // The provider can refuse the key, and a later answer can be a good one.
  const error = process.env.TEST_NO_KEY ? {error:{type:'provider.auth',status:401,message:'secret-output'}} : {}
  const time = {created:1,...(process.env.TEST_RUNNING ? {} : {completed:2})}
  const answer = {type:'assistant',model:{providerID:'fixture',id:'model'},time}
  const again = process.env.TEST_NO_KEY === 'repaired' ? [{type:'user',text},answer] : []
  // A second worker that the launcher sees only after it has read the session.
  if (process.env.TEST_SECOND) fs.writeFileSync(HOME+'/second','\n'.repeat(+process.env.TEST_SECOND))
  // Enter sends the kickoff, except when the window does not take it.
  const unsent = process.env.TEST_UNSENT && (process.env.TEST_UNSENT === 'stays' || !fs.existsSync(base+'/entered'))
  const running = process.env.TEST_FIELD === 'running session' ? [{type:'user',text:'Say hello.'}] : []
  console.log(JSON.stringify({info:{id:args[2],location:{directory}},messages:unsent ? running : late || args[2] !== used() ? [] : [
    {type:'user',text},{...answer,...error}, ...again]}))
} else {
  assert.equal(process.env.SLOPMEISTER_PROMPT_ROUTE,'')
  assert.equal(process.env.SLOPMEISTER_SECRET_BROKER,'1')
  assert.equal(args.at(-1),text)
  for (const tree of ['.agents','.claude']) {
    const skill = tree+'/skills/ci-rerun/'
    assert.ok(fs.readFileSync(skill+'SKILL.md','utf8').includes('ikarus ci rerun --run'))
    assert.ok(!fs.existsSync(skill+'scripts'))
  }
  const ships = process.env.TEST_SHIPS === '1'
  const gates = ['git push *','slop deliver *','*/slop deliver *','slop --json deliver *','*/slop --json deliver *',
    'ikarus deliver *','*/ikarus deliver *','ikarus --json deliver *','*/ikarus --json deliver *']
  if (TEST_TOOL === 'opencode') {
    assert.deepEqual(args.slice(0,-1),['--session',imported(),ws,'--standalone','--prompt'])
    const config = JSON.parse(process.env.OPENCODE_CONFIG_CONTENT)
    assert.equal(config.permission.bash['fixture blocked *'],'deny')
    for (const rule of gates.slice(ships ? 1 : 0)) assert.equal(config.permission.bash[rule] === 'deny',!ships)
    if (!ships) assert.equal(config.agent.build.permission.bash['?git? ?push? *'],'deny')
  } else {
    assert.equal(args[0],'--no-server')
    assert.equal(args[1],'--settings')
    assert.equal(args[2],path.join(ws,'.agents/agy-settings.json'))
    assert.equal(args.at(-2),'-i')
    const settings = JSON.parse(fs.readFileSync(args[2],'utf8'))
    assert.equal(settings.useG1Credits, false)
    assert.equal(settings.toolPermission, "always-proceed")
    assert.deepEqual(settings.trustedWorkspaces,[ws])
    const denied = JSON.parse(process.env.SLOPMEISTER_AGY_DENY)
    for (const gate of gates) {
      assert.equal(denied.includes('command('+gate+')'),!ships)
      assert.equal(settings.permissions.deny.includes('command('+gate+')'),!ships)
    }
    const store = HOME+'/.gemini/antigravity-cli'
    const db = new (require('node:sqlite').DatabaseSync)(store+'/conversation_summaries.db')
    db.exec('create table if not exists conversation_summaries(conversation_id primary key,workspace_uris,last_modified_time)')
    db.prepare('insert or replace into conversation_summaries values(?,?,CURRENT_TIMESTAMP)').run(id,JSON.stringify([pathToFileURL(ws).href]))
    db.close()
    const logs = store+'/brain/'+id+'/.system_generated/logs/'
    fs.mkdirSync(logs,{recursive:true})
    const user = {type:'USER_INPUT',created_at:new Date().toISOString(),content:'<USER_REQUEST>\n'+text+'\n</USER_REQUEST>'}
    const model = {type:'PLANNER_RESPONSE',model:'fixture/model'}
    for (const file of ['transcript.jsonl','transcript_full.jsonl']) {
      fs.writeFileSync(logs+file,JSON.stringify(user)+'\n'+JSON.stringify(model)+'\n')
    }
  }
}
