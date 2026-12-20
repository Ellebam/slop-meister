// A local Orca peer. Terminal creation records the same IDs in both views.
const fs = require('node:fs')
const path = require('node:path')
const {execFileSync} = require('node:child_process')
const {TEST_WS:ws, TEST_OWNER:owner, PLOT_SESSION_STATE_DIR:base, CODEX_HOME:codex} = process.env
const key = process.argv.slice(2,4).join(' ')
const handle = owner ? 'term_proof' : 'term_fixture'
const session = '00000000-0000-4000-8000-00000000000' + (owner ? 2 : 1)
const live = base+'/live'
const name = path.basename(ws)
fs.appendFileSync(base+'/calls',key+'\n')
let result = {}
switch (key) {
  case 'orchestration send': result = {messageId:'msg_test',requestId:'req_test'}; break
  case 'bot list': result = {bots:[{name:'sample',id:'sample-id'}]}; break
  case 'bot chats': result = {bot:'sample',chats:[{self:true,id:'chat',home:true}]}; break
  case 'repo list': result = {repos:[]}; break
  case 'terminal list':
    result = {truncated:false,terminals:[]}
    if (fs.existsSync(live)) result.terminals.push({handle,worktreePath:ws})
    if (owner) result.terminals.push({handle:'term_fixture',worktreePath:owner})
    break
  case 'terminal close':
    result = {close:{handle:'term_fixture',ptyKilled:true}}
    fs.unlinkSync(live)
    break
  case 'terminal create': {
    result = {terminal:{handle}}
    if (process.env.TEST_TOOL === 'codex') {
      const file = ws+'/.codex/hooks.json'
      const {hooks} = JSON.parse(fs.readFileSync(file,'utf8'))
      const config = fs.readFileSync(codex+'/config.toml','utf8')
      for (const [event, native] of [['PreToolUse','pre_tool_use'],['PermissionRequest','permission_request']]) {
        const group = hooks[event][0]
        group.event_name = native
        group.hooks[0].async = false
        const data = JSON.stringify(group,['async','command','event_name','hooks','matcher','timeout','type'])
        const hash = require('node:crypto').createHash('sha256').update(data).digest('hex')
        if (!config.includes(`[hooks.state."${file}:${native}:0:0"]\ntrusted_hash = 'sha256:${hash}'`))
          throw Error('missing hook trust at terminal creation')
      }
    }
    fs.writeFileSync(live,'')
    if (process.env.TEST_TOOL) execFileSync(base+'/'+name+'.command',[],{
      env:{...process.env,ORCA_TERMINAL_HANDLE:handle},timeout:15000})
    if (process.env.TEST_TOOL === 'claude') {
      const sessionId = fs.readFileSync(base+'/'+name+'.command','utf8').match(/--session-id ([a-f0-9-]+)/)[1]
      const rows = [
        {type:'user',sessionId,cwd:ws,message:{content:fs.readFileSync(base+'/'+name+'.md','utf8').trimEnd()}},
        {type:'assistant',sessionId,cwd:ws,message:{model:process.env.TEST_MODEL || 'fixture-model'}},
      ]
      fs.writeFileSync(process.env.CLAUDE_CONFIG_DIR+'/projects/'+sessionId+'.jsonl',rows.map(v=>JSON.stringify(v)+'\n').join(''))
      break
    }
    const items = [
      {type:'session_meta',payload:{cwd:ws,id:session}},
      {type:'turn_context',payload:{model:process.env.TEST_MODEL || 'fixture-model'}},
      {type:'response_item',payload:{role:'user',content:fs.readFileSync(base+'/'+name+'.md','utf8').trimEnd()}},
    ]
    fs.mkdirSync(codex+'/sessions',{recursive:true})
    fs.writeFileSync(codex+'/sessions/rollout-'+session+'.jsonl',items.map(v=>JSON.stringify(v)+'\n').join(''))
    break
  }
  case 'worktree ps': result = {worktrees:[{path:ws,agents:[{orcaSessionId:session,hasLivePty:true}]}]}; break
  default:
    if (key.startsWith('orchestration run-')) {
      const caller = process.argv[process.argv.indexOf('--from')+1]
      const objective = owner && caller === 'term_fixture' ? path.basename(owner) : name
      const id = process.env.TEST_GROUP && caller === 'term_fixture' ? 'run_abcdef12' : caller.replace('term_','run_')
      const pending = key.endsWith('current') && !fs.existsSync(base+'/'+objective+'.run')
      result = {run:pending ? null : {id,objective,coordinator_handle:caller,legacy:0}}
    }
}
console.log(JSON.stringify({ok:true,result}))
