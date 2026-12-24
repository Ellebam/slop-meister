// Only emit a confirming transcript after checking the actual client arguments and policy.
const assert = require('node:assert/strict')
const fs = require('node:fs')
const path = require('node:path')
const {pathToFileURL} = require('node:url')
const ws = process.cwd()
const {HOME, TEST_TOOL, PLOT_SESSION_STATE_DIR: base} = process.env
const id = '00000000-0000-4000-8000-000000000002'
const args = process.argv.slice(2)
const text = fs.readFileSync(base+'/'+path.basename(ws)+'.md','utf8').trimEnd()
if (args[0] === 'session') {
  console.log(JSON.stringify([{created:Date.now(),directory:ws,id}]))
} else if (args[0] === 'export') {
  console.log(JSON.stringify({info:{id,directory:ws},messages:[
    {info:{role:'user'},parts:[{type:'text',text}]},
    {info:{role:'assistant',providerID:'fixture',modelID:'model'}}]}))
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
    assert.deepEqual(args.slice(0,-1),[ws,'-m','fixture/model','--prompt'])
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
