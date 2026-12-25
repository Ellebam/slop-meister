import { spawnSync } from 'node:child_process'
import { readFileSync } from 'node:fs'
import { homedir } from 'node:os'
import { join } from 'node:path'

// Run this same reader on each machine. Only numeric observations cross SSH.
async function collect(start, end, plots) {
  const fs = await import('node:fs')
  const { join, basename, dirname } = await import('node:path')
  const { execFileSync } = await import('node:child_process')
  const home = (await import('node:os')).homedir()
  if (parseInt(process.versions.node) < 22) throw Error()
  const groups = plots.map(() => [])
  let unread = 0

  function* logs(dir, depth) {
    let entries
    try {
      if (fs.realpathSync(dir) !== dir) throw Error()
      entries = fs.readdirSync(dir, { withFileTypes: true })
    } catch { unread++; return }
    for (const file of entries) {
      const path = join(dir, file.name)
      if (depth && file.isDirectory()) yield* logs(path, depth - 1)
      if (!depth && file.isFile() && file.name.endsWith('.jsonl')) yield path
    }
  }

  async function session(path) {
    const stat = fs.lstatSync(path)
    if (stat.mtimeMs < start || !stat.size) return
    if (!stat.isFile() || stat.nlink !== 1 || stat.size > 512 * 1024 ** 2) throw Error()
    let begin, first, last, cwd, kickoff, index, finished, green, codexInput
    let wait = 0, stall = 0, gaps = 0, rounds = 0
    const requests = new Map(), calls = new Map(), pushes = []

    function command(cmd, ok, output, time) {
      if (typeof cmd !== 'string') return
      // A redirect is common for long checks. Only the last command owns the exit code.
      const last = cmd.trim().split(/\n|;|&&/).at(-1).trim()
      const check = /^(?:\S*\/)?(?:task check|(?:slop|ikarus) (?:spine gate|check))(\s|$)/
      if (check.test(last)) {
        const simple = !/[|;&]/.test(last.replaceAll('2>&1', '')) &&
          !/ --(?:help|list|dry|status)\b/.test(last)
        green = simple && ok ? time : undefined
      }
      if (/^(?:\S*\/)?(?:slop(?:meister)?|ikarus) review run .*--mode[ =]diff\b/.test(last) &&
          !/ --(?:help|status)\b/.test(last)) rounds++
      if (!ok || !green || time < green || typeof output !== 'string' ||
          !/(?:^|\s)(?:\S*\/)?(?:(?:slop|ikarus) (?:--json )?deliver|deliver\.py)\b/.test(cmd)) return
      for (const line of output.split('\n')) {
        if (!line.includes('"pushed"')) continue
        try {
          if (JSON.parse(line).pushed === true) {
            pushes.push(time - green)
            green = undefined
            break
          }
        } catch { /* Other command output is not a delivery receipt. */ }
      }
    }

    const stream = fs.createReadStream(path, {
      flags: fs.constants.O_RDONLY | fs.constants.O_NOFOLLOW, encoding: 'utf8', end: stat.size, highWaterMark: 256 * 1024
    })
    let done = false, tail = ''
    for await (const chunk of stream) {
      const lines = (tail + chunk).split('\n')
      tail = lines.pop()
      if (tail.length > 16 * 1024 ** 2) throw Error()
      for (const line of lines) {
        if (!line) continue
        const row = JSON.parse(line)
        const p = row.payload ?? {}, msg = row.message ?? p
        if (row.isSidechain || row.entrypoint === 'sdk-cli') return
        if (row.type === 'session_meta') {
          if (p.source?.subagent || p.source === 'exec' || p.parent_thread_id ||
              p.thread_source === 'guardian_review' || p.originator === 'codex_exec') return
          cwd = p.cwd
        }
        cwd ??= row.cwd
        const time = Date.parse(row.timestamp)
        if (!Number.isFinite(time)) continue
        begin ??= time
        if (begin < start || begin >= end || (!kickoff && time - begin > 90000)) return
        if (time >= end) { done = true; break }
        const parts = Array.isArray(msg.content) ? msg.content : []
        if (row.type === 'user' || p.role === 'user' || p.type === 'user_message') {
          const text = msg.content ?? p.message
          if (!kickoff && /^Mode: (spine|freeform)\s*$/m.test(
            Array.isArray(text) ? parts.map(c => c.text).join('\n') : text)) {
            if (!/\/(?:\.worktrees|sessions)\/[^/]+$/.test(cwd)) return
            index = plots.findIndex(([plot]) => basename(cwd).startsWith(plot + '-'))
            if (index < 0) return
            kickoff = true
          }
          if (finished && time >= finished) {
            wait += time - finished
            finished = undefined
          }
        }
        if (!kickoff) continue
        if (row.type === 'assistant' || p.role === 'assistant' ||
            ['function_call', 'custom_tool_call', 'agent_message'].includes(p.type)) {
          first ??= time
          if (time - last > 1800000) { stall += time - last; gaps++ }
          last = Math.max(last ?? time, time)
        }
        if (msg.stop_reason === 'end_turn' || p.type === 'task_complete') finished = time
        if (row.type === 'assistant' && msg.id && msg.usage) {
          const u = msg.usage
          const counts = [u.input_tokens, u.cache_creation_input_tokens, u.cache_read_input_tokens]
          requests.set(msg.id, counts.every(Number.isSafeInteger) ? counts.reduce((a,b) => a+b) : NaN)
        }
        if (p.type === 'token_count' && p.info)
          codexInput = p.info.total_token_usage?.input_tokens
        if (p.item?.type === 'CommandExecution') {
          const item = p.item
          command(item.command?.at(-1), item.exit_code === 0, item.aggregated_output, time)
        }
        for (const part of parts) {
          if (part.type === 'tool_use' && part.name === 'Bash') calls.set(part.id, part.input?.command)
          if (part.type === 'tool_result') {
            command(calls.get(part.tool_use_id), !part.is_error, part.content, time)
            calls.delete(part.tool_use_id)
          }
        }
      }
      if (done) break
    }
    if (!first) return
    const name = basename(cwd)
    const dir = process.env.PLOT_SESSION_STATE_DIR || join(home, '.slopmeister/checkout/tmp/plot-session')
    let launch = begin
    try {
      const mtime = Math.round(fs.lstatSync(join(dir, name + '.command')).mtimeMs)
      if (mtime <= begin && begin - mtime <= 90000) launch = mtime
    } catch { /* Removed launch files leave only the first log time. */ }
    const input = requests.size ? [...requests.values()].reduce((a,b) => a+b) : codexInput
    groups[index].push({ name, root: dirname(dirname(cwd)), launch, rounds,
      values: [first - begin, launch === begin ? null : first - launch,
        Number.isSafeInteger(input) ? input : null, wait, stall, gaps, pushes] })
  }

  // The cost record keeps a review after its workspace is gone. Older weeks have only the files.
  const recorded = new Map()
  try {
    const file = join(home, '.local/state/slop/cost.jsonl')
    if (fs.realpathSync(file) !== file) throw Error()
    for (const line of fs.readFileSync(file, 'utf8').split('\n').filter(Boolean)) {
      try {
        const r = JSON.parse(line)
        if (r.kind === 'review' && r.mode === 'diff' && r.verdict && r.start * 1000 >= start && r.start * 1000 < end)
          recorded.set(r.task, (recorded.get(r.task) ?? 0) + 1)
      } catch { unread++ }
    }
  } catch (e) { if (e.code !== 'ENOENT') unread++ }

  function reviews({ root, name }) {
    if (recorded.has(name)) return recorded.get(name)
    if (join(root) !== root || !root.startsWith(home + '/') || !/^[\w.-]+$/.test(name)) return 0
    const old = join(root, '.git/slopmeister-config/reviews')
    try {
      if (fs.realpathSync(old) === old)
        return fs.readdirSync(old).filter(f => f.startsWith(name) &&
          /^-diff(?:\.round-\d+)?\.json$/.test(f.slice(name.length))).length
    } catch (e) { if (e.code !== 'ENOENT') unread++ }
    return 0
  }

  const gh = args => execFileSync('gh', args, {
    timeout: 60000, stdio: ['ignore', 'pipe', 'ignore'], env: { ...process.env, GH_PROMPT_DISABLED: '1' }, encoding: 'utf8'
  })

  // GitHub follows a rename here. A search for the old name finds nothing and names no error.
  const names = new Map()
  function present(repo) {
    const key = repo.toLowerCase()
    if (!names.has(key)) {
      let name = null
      try { name = gh(['api', 'repos/' + repo, '--jq', '.full_name']).trim() } catch { /* Unknown to this login. */ }
      names.set(key, /^[\w-]+\/[\w.-]+$/.test(name) ? name : null)
    }
    return names.get(key)
  }

  // The folder keeps its name when the repository gets a new one. Ask GitHub only about its own addresses.
  const origins = new Map()
  function origin(root) {
    if (!origins.has(root)) {
      let url = ''
      try {
        url = execFileSync('git', ['config', '--file', join(root, '.git/config'), '--get', 'remote.origin.url'],
          { timeout: 10000, stdio: ['ignore', 'pipe', 'ignore'], encoding: 'utf8' }).trim()
      } catch { /* A removed checkout has no address and gets no delivery. */ }
      const found = /^(?:(?:https|ssh):\/\/(?:[^@/]+@)?github\.com\/|(?:[^@/]+@)?github\.com:)([\w-]+\/[\w.-]+?)(?:\.git)?\/?$/i.exec(url)
      origins.set(root, found && present(found[1]))
    }
    return origins.get(root)
  }

  const searched = new Set()
  function deliveries(given, sessions) {
    const repo = present(given)
    // Two names of one repository would count its deliveries twice.
    if (!repo || searched.has(repo)) throw Error()
    searched.add(repo)
    const pulls = new Map()
    const day = ms => new Date(ms).toISOString().slice(0, 10)
    for (const field of ['created', 'merged']) {
      const rows = JSON.parse(gh(['pr', 'list', '--repo', repo, '--state', 'all',
        '--search', field + ':' + day(start) + '..' + day(end), '--limit', '1000',
        '--json', 'number,headRefName,createdAt,mergedAt']))
      if (!Array.isArray(rows) || rows.length >= 1000) throw Error()
      for (const row of rows) {
        if (!Number.isSafeInteger(row.number) || typeof row.headRefName !== 'string' ||
            !Number.isFinite(Date.parse(row.createdAt)) ||
            (row.mergedAt !== null && !Number.isFinite(Date.parse(row.mergedAt)))) throw Error()
        pulls.set(row.number, row)
      }
    }
    const results = []
    const inWindow = n => n >= start && n < end
    const branches = new Set(), repeated = new Set()
    for (const { headRefName } of pulls.values()) {
      if (branches.has(headRefName)) repeated.add(headRefName)
      branches.add(headRefName)
    }
    for (const row of pulls.values()) {
      const created = Date.parse(row.createdAt), merged = Date.parse(row.mergedAt)
      if (!inWindow(created) && !inWindow(merged)) continue
      const matches = repeated.has(row.headRefName) ? [] : sessions.filter(s =>
        s.name === row.headRefName && s.launch <= created && origin(s.root) === repo)
      const launch = matches.length ? Math.min(...matches.map(s => s.launch)) : null
      const rounds = matches.length ? reviews(matches[0]) || matches.reduce((n, s) => n + s.rounds, 0) : 0
      results.push([created, inWindow(merged) ? merged : null, launch, rounds || null])
    }
    return results
  }

  for (const [dir, depth] of [['.claude/projects', 1], ['.codex/sessions', 3]]) {
    for (const path of logs(join(home, dir), depth)) {
      try { await session(path) } catch { unread++ }
    }
  }
  const rows = groups.map((group, i) => [group.map(s => s.values), plots[i].slice(1).map(repo => {
    try { return deliveries(repo, group) } catch { return null }
  })])
  return [unread, ...rows]
}

function bound(value) {
  const date = new Date(value)
  if (![date.toISOString().slice(0, 10), date.toISOString().replace('.000Z', 'Z')].includes(value)) throw Error()
  return +date
}

function median(values, unit = 1) {
  if (!values.length) return null
  values.sort((a, b) => a - b)
  const i = values.length / 2
  return +((values[Math.floor(i)] + values[Math.ceil(i) - 1]) / (2 * unit)).toFixed(3)
}

function summary(sessions, pulls, start, days) {
  const column = i => sessions.map(row => row[i]).filter(Number.isFinite)
  const sum = values => values.reduce((a, b) => a + b, 0)
  const hours = i => +(sum(column(i)) / 3600000).toFixed(2)
  const pushes = sessions.flatMap(row => row[6])
  const opened = pulls?.filter(([created]) => created >= start) ?? []
  const times = opened.filter(row => row[2] !== null).map(([created,, launch]) => created - launch)
  const rounds = opened.map(row => row[3]).filter(Number.isFinite)
  const merges = pulls?.filter(row => row[1] !== null).length ?? null
  return {
    sessions: sessions.length, first_s: median(column(0), 1000),
    launcher_s: median(column(1), 1000), launcher_n: column(1).length,
    input: median(column(2)), input_n: column(2).length,
    wait_h: hours(3), stall_h: hours(4), stalls: sum(column(5)),
    green_push_min: median(pushes, 60000), pushes: pushes.length,
    pr_min: median(times, 60000), pr_n: times.length,
    diff_per_pr: rounds.length ? +(sum(rounds) / rounds.length).toFixed(2) : null,
    diff_n: rounds.length, merges, merges_day: merges === null ? null : +(merges / days).toFixed(3)
  }
}

function report(args, local, peer) {
  const [start, end, plots] = args
  const days = (end - start) / 86400000
  const out = { from: new Date(start).toISOString(), until: new Date(end).toISOString(), local: { unread: local[0] }, peer: peer && { unread: peer[0] }, both: {} }
  for (const [i, [plot, ...repos]] of plots.entries()) {
    const [here, a] = local[i + 1], [there, b] = peer?.[i + 1] ?? [[], []]
    // Both hosts query the same forge. Pair by times only and leave collisions unattributed.
    const all = [], left = [], right = []
    let covered = repos.length > 0
    for (const j of repos.keys()) {
      if (!a[j] || !b[j]) { covered = false; continue }
      const key = row => row[0] + '/' + row[1]
      const order = (x, y) => key(x).localeCompare(key(y))
      const x = a[j].sort(order), y = b[j].sort(order)
      if (x.length !== y.length || x.some((row, k) => key(row) !== key(y[k]))) {
        covered = false
        continue
      }
      for (const [k, row] of x.entries()) {
        const duplicate = [x[k - 1], x[k + 1]].some(r => r && key(r) === key(row))
        if (duplicate || row[2] === y[k][2]) {
          all.push([row[0], row[1], null, null])
        } else if (y[k][2] === null || (row[2] !== null && row[2] < y[k][2])) {
          left.push(row)
          all.push(row)
        } else {
          right.push(y[k])
          all.push(y[k])
        }
      }
    }
    out.local[plot] = summary(here, covered ? left : null, start, days)
    if (peer) {
      out.peer[plot] = summary(there, covered ? right : null, start, days)
      out.both[plot] = summary([...here, ...there], covered ? all : null, start, days)
    }
  }
  return out
}

async function main() {
  const [from, until, peer, ...specs] = process.env.MEASURE_ARGS.trim().split(/\s+/)
  const start = bound(from), end = bound(until)
  const plots = specs.map(s => s.split('=')).sort((a,b) => b[0].length - a[0].length)
  const names = new Set(['unread'])
  const repos = new Set()
  const valid = /^[a-z0-9][a-z0-9_-]{0,62}$/
  if (!(end > start) || !plots.length || !peer || !valid.test(peer)) throw Error()
  for (const [name, ...sources] of plots) {
    if (!valid.test(name) || names.has(name)) throw Error()
    names.add(name)
    for (const repo of sources) {
      if (!/^[\w-]+\/[\w.-]+$/.test(repo) || repos.has(repo.toLowerCase())) throw Error()
      repos.add(repo.toLowerCase())
    }
  }
  const config = join(homedir(), '.ssh/slopmeister-remote.conf')
  if (!readFileSync(config, 'utf8').split('\n').some(line => {
    const [key, ...aliases] = line.trim().split(/\s+/)
    return key.toLowerCase() === 'host' && aliases.includes(peer)
  })) throw Error()
  const args = [start, end, plots]
  const local = await collect(...args)
  const remote = spawnSync('ssh', ['-F', config,
    '-oBatchMode=yes', '-oStrictHostKeyChecking=yes', '-oConnectTimeout=10', peer, 'node --input-type=module -'], {
    input: 'console.log(JSON.stringify(await (' + collect + ')(...' + JSON.stringify(args) + ')))',
    timeout: 300000, maxBuffer: 8 * 1024 ** 2, encoding: 'utf8'
  })
  if (remote.status === 0) {
    try {
      const other = JSON.parse(remote.stdout)
      const whole = v => Number.isSafeInteger(v) && v >= 0
      const numeric = v => v === null || whole(v)
      if (other.length === local.length && whole(other[0]) &&
          other.slice(1).every(([samples, sources], i) =>
            samples.every(row => row.length === 7 && row.slice(0, 3).every(numeric) && row.slice(3, 6).every(whole) && row[6].every(whole)) &&
            sources.length === plots[i].length - 1 &&
            sources.every(rows => rows === null || rows.every(row => row.length === 4 && whole(row[0]) && row.every(numeric)))))
        return report(args, local, other)
    } catch { /* Never echo untrusted host output. */ }
  }
  console.error('Peer not read. Check the pinned alias, SSH access and runtime.')
  return report(args, local, null)
}

try {
  console.log(JSON.stringify(await main()))
} catch {
  console.error('Check UTC dates, peer, plots and local data access.')
  process.exitCode = 1
}
