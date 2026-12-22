// Only the three writes below can advance the recorded run.
const assert = require('node:assert/strict')
const fs = require('node:fs')
const [provider,...args] = process.argv.slice(2)
const option = key => args[args.indexOf(key)+1]
const state = JSON.parse(fs.readFileSync('run.json'))
const attempt = state.attempt || 1
const sha = state.merged ? 'b'.repeat(40) : state.sha
const branch = state.merged ? 'main' : 'task'
// Recorded from run 50859167671, where GitHub dropped a job, and run 50902074863, which a newer push stopped.
const recorded = {
  dropped:{run:'failure',job:{id:11,name:'install (macos-15, aarch64-apple-darwin)',status:'completed',conclusion:'cancelled',
    created_at:'2026-12-21T17:49:11Z',started_at:'2026-12-21T17:49:11Z',completed_at:'2026-12-21T18:04:12Z',
    labels:['macos-15'],runner_id:0,runner_name:'',runner_group_id:0,steps:[]}},
  stopped:{run:'cancelled',job:{id:11,name:'tests',status:'completed',conclusion:'failure',
    created_at:'2026-12-21T21:29:57Z',started_at:'2026-12-21T21:30:00Z',completed_at:'2026-12-21T21:30:04Z',
    labels:['ubuntu-24.04'],runner_id:1000010857,runner_name:'GitHub Actions 1000010857',runner_group_id:0}}
}[state.recorded]
const result = attempt === 1 ? 'failed' : 'succeeded'
const status = attempt === 1 ? 'failed' : 'success'
const conclusion = attempt === 1 ? 'failure' : 'success'
const endpoint = args.at(-1).split('?')[0]
fs.appendFileSync('calls',JSON.stringify(args)+'\n')

// More output than one call may return, so the state after the restart stays unread.
if (state.unread && attempt === 2) {
  process.stdout.write('x'.repeat(9*1024*1024),()=>process.exit(0))
  return
}

function mutate() {
  fs.appendFileSync('writes',provider+'\n')
  fs.writeFileSync('run.json',JSON.stringify({...state,attempt:attempt+1}))
  if (state.uncertain) {
    console.error('sensitive-provider-diagnostic')
    process.exit(1)
  }
}

function github() {
  if (option('--method') === 'POST') {
    assert.equal(endpoint,'repos/example/project/actions/runs/7/rerun-failed-jobs')
    mutate()
    process.exit(0)
  }
  const repo = {id:1,full_name:'example/project',default_branch:'main'}
  if (endpoint === 'repos/example/project') return repo
  if (endpoint.endsWith('/pulls')) return state.merged ? [{merged_at:'2026-01-01',merge_commit_sha:sha,
    head:{ref:'task',sha:state.sha,repo},base:{ref:'main',repo}}] : []
  if (endpoint.endsWith('/jobs/11/logs')) {
    assert.ok(args.includes('--allow-escape-sequences'))
    console.log('FAILED tests/a::one[2] - assertion\nFAILED tests/a::two - busy\nFAILED tests/a::two - duplicate\nFAILED $(touch owned)::ignore')
    process.exit(0)
  }
  if (endpoint.endsWith('/jobs')) {
    const n = endpoint.endsWith('/attempts/1/jobs') ? 1 : attempt
    if (recorded) return {jobs:[n===(state.first || 1) ? {...recorded.job,run_attempt:n}
      : {...recorded.job,id:12,conclusion:'success',runner_id:1000010742,run_attempt:n,started_at:'2026-12-21T18:39:22Z'}]}
    return {jobs:[
      {id:10+n,name:'flaky',status:'completed',conclusion:n===1?'failure':'success',run_attempt:n},
      {id:20+n,name:'control',status:'completed',conclusion:'success',run_attempt:n,
        started_at:'2026-01-01T00:00:00Z',completed_at:'2026-01-01T00:00:01Z'}]}
  }
  assert.equal(endpoint,'repos/example/project/actions/runs/7')
  return {id:7,repository:repo,head_repository:{id:state.foreign?42:1},head_branch:branch,
    head_sha:sha,status:'completed',
    conclusion:recorded && attempt===(state.first || 1) ? recorded.run : conclusion,run_attempt:attempt,event:'push'}
}

function gitlab() {
  const job = (id,name,status) => ({id,name,status,stage:'test',tag:false,pipeline:{id:7}})
  if (option('--method') === 'POST') {
    assert.equal(endpoint,'projects/1/jobs/11/retry')
    mutate()
    return job(12,'flaky','pending')
  }
  if (endpoint === 'projects/example%2Fproject') return {id:1,path_with_namespace:'example/project',default_branch:'main'}
  if (endpoint.endsWith('/merge_requests')) return state.merged ? [{state:'merged',sha:state.sha,merge_commit_sha:sha,
    source_branch:'task',target_branch:'main',source_project_id:1,target_project_id:1}] : []
  if (endpoint.endsWith('/jobs')) {
    const jobs = [job(10+attempt,'flaky',status),job(20,'control','success')]
    if (attempt === 2 && args.at(-1).includes('include_retried=true')) jobs.push(job(11,'flaky','failed'))
    return jobs
  }
  assert.equal(endpoint,'projects/1/pipelines/7')
  return {id:7,project_id:state.foreign?42:1,ref:branch,sha,source:'push',status}
}

function azure() {
  const resource = option('--resource')
  if (option('--http-method') === 'PATCH') {
    assert.equal(resource,'stages')
    assert.ok(args.includes('stageRefName=Test'))
    assert.deepEqual(JSON.parse(fs.readFileSync(option('--in-file'))),{state:'retry',forceRetryAllJobs:false})
    mutate()
    return null
  }
  if (resource === 'repositories') return {id:'repo-id',name:'repository',project:{name:'project'},defaultBranch:'refs/heads/main'}
  if (resource === 'builds') return {id:7,repository:{id:state.foreign?42:'repo-id',type:'TfsGit'},
    sourceBranch:'refs/heads/'+branch,sourceVersion:sha,reason:'individualCI',status:'completed',result}
  if (resource === 'pullRequests') return {value:state.merged ? [{status:'completed',sourceRefName:'refs/heads/task',
    targetRefName:'refs/heads/main',repository:{id:'repo-id'},lastMergeSourceCommit:{commitId:state.sha},lastMergeCommit:{commitId:sha}}] : []}
  assert.equal(resource,'timeline')
  return {records:[
    {id:'stage-id',name:'Test',identifier:'Test',type:'Stage',result,attempt},
    {id:'job-id',name:'flaky',type:'Job',attempt,result,state:'completed'},
    {id:'control-id',name:'control',type:'Job',attempt:1,result:'succeeded',state:'completed'}]}
}
console.log(JSON.stringify(({gh:github,glab:gitlab,az:azure})[provider]()))
