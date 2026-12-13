import {resolve, sep,basename} from 'node:path';
import {programNames, fileClasses, isHost, modelName} from './snapshot.mjs';

const stamp = value => typeof value === 'string' && Number.isFinite(Date.parse(value)) ? new Date(value).toISOString() : null;
const identifier = value => typeof value === 'string' && /^[\w:.-]{1,200}$/.test(value) ? value : '';
const webKinds = new Set(['web.search', 'web.open', 'web.find', 'web.screenshot']);
// Every Claude Code tool call gets one of these fixed kinds. A tool outside this list reads as the kind 'tool'.
const claudeTools = {Bash: 'command', Read: 'file read', Grep: 'file read', Glob: 'file read', LS: 'file read', Write: 'file edit', Edit: 'file edit',
  MultiEdit: 'file edit', NotebookEdit: 'file edit', WebFetch: 'external tool', WebSearch: 'external tool', Agent: 'subagent', Task: 'subagent'};
// Every Antigravity tool call gets one of these fixed kinds. Any other tool reads as 'tool'.
const agyTools = {run_command: 'command', read_file: 'file read', edit_file: 'file edit', write_file: 'file edit', search_web: 'external tool',
  invoke_subagent: 'subagent', manage_subagents: 'subagent', swarm: 'subagent'};
const tokens = value => Number.isSafeInteger(value) && value >= 0 && value <= 1e9 ? value : null;
// One answer of a model. Only the count of its output tokens and validated model identifier are exported.
const modelCall = (session, sourceId, time, count, rawType, model = '') => ({id: `${session.id}:${sourceId}`, sourceId, host: session.host, sender: session.id,
  receiver: `${session.host}:model`, kind: 'model call', subject: 'Model call', time, observedAt: new Date().toISOString(), status: 'completed',
  tokens: tokens(count), rawType, ...(modelName(model) ? {model: modelName(model)} : {}), provenance: 'Native usage record; token count only, private payload omitted'});

// A command gives fixed words only: its program, a harvest step and whether it talks to the code host.
// Only the first words of a plain command are read. A wrapped command stays generic.
const STEPS = [['gh pr merge', 'merge'], ['gh pr create', 'pull request'], ['git worktree remove', 'remove worktree'], ['git branch -d', 'delete branch'],
  ['git branch -D', 'delete branch'], ['git push', 'push'], ['slopmeister-vault commit', 'vault commit']];
const REMOTE = new Set(['push', 'fetch', 'pull', 'clone']);
export function commandWords(script) {
  if (typeof script !== 'string') return {program: null, step: null, github: false};
  const words = script.trimStart().slice(0, 400).split(/\s+/, 4), first = basename(words[0] || ''), lead = [first, ...words.slice(1)].join(' ') + ' ';
  return {program: programNames.has(first) ? first : null, step: STEPS.find(([text]) => lead.startsWith(text + ' '))?.[1] ?? null,
    github: first === 'gh' || first === 'git' && REMOTE.has(words[1])};
}
// The class of a file by its name. The name itself is never exported.
const EXTENSIONS = new Map(Object.entries({code: 'js mjs cjs ts tsx jsx py go rs sh c h cpp java rb php swift kt css html vue sql tf', document: 'md txt rst adoc',
  config: 'json yaml yml toml ini cfg conf lock', data: 'csv tsv jsonl xml', image: 'png jpg jpeg gif svg webp'})
  .flatMap(([name, list]) => list.split(' ').map(extension => [extension, name])));
export function fileClass(path) {
  if (typeof path !== 'string') return null;
  const name = basename(path).toLowerCase(), found = /(^test_|[._]test\.|\.spec\.)/.test(name) ? 'test' : EXTENSIONS.get(name.slice(name.lastIndexOf('.') + 1));
  return fileClasses.has(found) ? found : null;
}

// Native classifications are evidence. Command text, queries and results are never exported.
export function projectActivity(record, session, vault, pending = new Map()) {
  if (!isHost(session.host) || !identifier(session.id)) return [];
  if (['assistant', 'user'].includes(record?.type)) return projectClaude(record, session, vault, pending);
  if (['PLANNER_RESPONSE', 'GENERIC'].includes(record?.type)) return projectAgy(record, session, vault, pending);
  const payload = record?.payload, item = payload?.item;
  if (record?.type === 'event_msg' && payload?.type === 'token_count') {
    const time = stamp(record.timestamp), usage = payload.info?.last_token_usage;
    return time && usage && typeof usage === 'object' ? [modelCall(session, 'tokens-' + Date.parse(time), time, usage.output_tokens, 'token_count')] : [];
  }
  if (record?.type !== 'event_msg' || payload?.type !== 'item_completed' || !item) return [];
  const sourceId = identifier(item.id), time = stamp(record.timestamp);
  if (!sourceId || !time) {
    if(['CommandExecution','FileChange','Extension'].includes(item.type))throw Error('Unusable activity metadata');
    return [];
  }
  const base = {host: session.host, sender: session.id, time, observedAt: new Date().toISOString(),
    sourceId, provenance: 'Native completed item; reported by the agent runtime, private payload omitted'};
  const event = (kind, receiver, status, suffix = '') => ({...base, id: `${session.id}:${sourceId}${suffix}`,
    kind, receiver, status, rawType: item.type, subject: kind[0].toUpperCase() + kind.slice(1)});
  const inVault = path => typeof path === 'string' && vault && session.workspace &&
    resolve(session.workspace, path).startsWith(resolve(vault) + sep);
  if (item.type === 'CommandExecution' && ['completed', 'failed'].includes(item.status)) {
    const command = Array.isArray(item.command) ? item.command : [], program = typeof command[0] === 'string' ? basename(command[0]) : '';
    // A shell that only wraps one script gives the words of that script.
    const words = commandWords(['bash', 'zsh', 'sh'].includes(program) && ['-lc', '-c'].includes(command[1]) ? command[2] : command.join(' '));
    const events = [{...event('command', session.host, item.status), ...words, program: words.program ?? (programNames.has(program) ? program : null),
      exitCode:Number.isInteger(item.exit_code)&&item.exit_code>=0&&item.exit_code<=255?item.exit_code:null}];
    for (const [index, parsed] of (Array.isArray(item.parsed_cmd) ? item.parsed_cmd.slice(0, 100) : []).entries()) {
      if (parsed?.type === 'read' && inVault(parsed.path)) events.push(event('vault read', `${session.host}:vault`,
        'reported', `:read:${index}`));
    }
    return events;
  }
  if (item.type === 'FileChange' && ['completed', 'failed'].includes(item.status) && item.changes && typeof item.changes === 'object'&&!Array.isArray(item.changes)) {
    return Object.keys(item.changes).slice(0, 100).map((path, index) => ({...event(inVault(path) ? 'vault edit' : 'file edit',
      inVault(path) ? `${session.host}:vault` : `${session.id}:workspace`, item.status, `:file:${index}`), fileClass: fileClass(path)}));
  }
  if (item.type === 'Extension' && webKinds.has(item.kind)) return [event('external tool', `${session.host}:tool:web`, 'observed')];
  return [];
}

function projectClaude(record, session, vault, pending) {
  const time = stamp(record.timestamp), blocks = record.message?.content;
  if (!time || !Array.isArray(blocks)) return [];
  const events = [], answer = identifier(record.message.id);
  // One answer is stored as one record per content block. Only its first record counts.
  if (record.type === 'assistant' && answer && record.message.usage && !(record.apiBlockIndex > 0))
    events.push(modelCall(session, answer, time, record.message.usage.output_tokens, 'usage', record.message.model));
  for (const block of blocks.slice(0, 100)) {
    if (block?.type === 'tool_use' && record.type === 'assistant') {
      const sourceId = identifier(block.id); if (!sourceId) continue;
      const path = block.input?.file_path ?? block.input?.path, isVault = typeof path === 'string' && vault && session.workspace &&
        resolve(session.workspace, path).startsWith(resolve(vault) + sep);
      if (typeof block.name !== 'string') continue;
      const mcp = block.name.startsWith('mcp__');
      let kind = mcp ? 'external tool' : Object.hasOwn(claudeTools, block.name) ? claudeTools[block.name] : 'tool', receiver = session.host;
      if (kind.startsWith('file ')) { if (isVault) kind = kind.replace('file', 'vault'); receiver = isVault ? `${session.host}:vault` : `${session.id}:workspace`; }
      else if (kind === 'external tool') receiver = `${session.host}:tool:${mcp ? 'mcp' : 'web'}`;
      const event = {id: `${session.id}:${sourceId}`, sourceId, host: session.host, sender: session.id, receiver, kind,
        subject: kind[0].toUpperCase() + kind.slice(1), time, observedAt: new Date().toISOString(), status: 'requested',
        rawType: 'tool_use', provenance: 'Native typed tool call; intent only until a matching result, private payload omitted',
        ...(block.name === 'Bash' ? commandWords(block.input?.command) : {}), fileClass: fileClass(block.input?.file_path)};
      pending.set(sourceId, event); events.push(event);
    } else if (block?.type === 'tool_result' && record.type === 'user' && pending.has(block.tool_use_id)) {
      const event = pending.get(block.tool_use_id); pending.delete(block.tool_use_id);
      // A background task receipt is not completion of its work.
      const background = record.toolUseResult?.backgroundTaskId;
      events.push({...event, time, observedAt: new Date().toISOString(), rawType: 'tool_result',
        status: background ? 'running' : block.is_error === true ? 'failed' : 'completed',
        provenance: 'Native matching tool result; reported outcome, private output omitted'});
    }
    while (pending.size > 100) pending.delete(pending.keys().next().value);
  }
  return events;
}

function projectAgy(record, session, vault, pending) {
  const time = stamp(record.created_at), prefix = identifier(session.scope) ? `agy-${session.scope}` : 'agy';
  if (!time) return [];
  if (record.type === 'GENERIC') {
    const idx = Number.isSafeInteger(record.step_index) && record.step_index >= 0 ? record.step_index : null;
    // Require exact result step_index (planner.step_index + 1 + callIndex) so an unindexed or lost result never shifts pending calls.
    if (idx === null) return [];
    const key = `${prefix}:${idx}`;
    if (!pending.has(key)) return [];
    const event = pending.get(key); pending.delete(key);
    const status = record.status === 'RUNNING' ? 'running' : record.status === 'ERROR' ? 'failed' : 'completed';
    return [{...event, time, observedAt: new Date().toISOString(), rawType: 'tool_result', status,
      provenance: 'Native matching tool result; reported outcome, private output omitted'}];
  }
  const step = Number.isSafeInteger(record.step_index) && record.step_index >= 0 ? record.step_index : null;
  if (step === null) return [];
  const events = [];
  if (tokens(record.output_tokens) !== null)
    events.push(modelCall(session, `${prefix}-${step}:model`, time, record.output_tokens, 'planner_response', record.model));
  const calls = Array.isArray(record.tool_calls) ? record.tool_calls.slice(0, 100) : [];
  for (const [index, call] of calls.entries()) {
    if (!call || typeof call.name !== 'string') continue;
    const args = call.args && typeof call.args === 'object' ? call.args : {};
    const path = typeof args.Path === 'string' ? args.Path : null;
    const isVault = Boolean(path && vault && session.workspace && resolve(session.workspace, path).startsWith(resolve(vault) + sep));
    let kind = Object.hasOwn(agyTools, call.name) ? agyTools[call.name] : 'tool', receiver = session.host;
    if (kind.startsWith('file ')) { if (isVault) kind = kind.replace('file', 'vault'); receiver = isVault ? `${session.host}:vault` : `${session.id}:workspace`; }
    else if (kind === 'external tool') receiver = `${session.host}:tool:web`;
    const sourceId = `${prefix}-${step}-${index}`;
    const event = {id: `${session.id}:${sourceId}`, sourceId, host: session.host, sender: session.id, receiver, kind,
      subject: kind[0].toUpperCase() + kind.slice(1), time, observedAt: new Date().toISOString(), status: 'requested', rawType: 'tool_use',
      provenance: 'Native typed tool call; intent only until a matching result, private payload omitted',
      ...(call.name === 'run_command' ? commandWords(args.CommandLine) : {}), fileClass: kind.startsWith('file ') ? fileClass(path) : null};
    pending.set(`${prefix}:${step + 1 + index}`, event); events.push(event);
    while (pending.size > 100) pending.delete(pending.keys().next().value);
  }
  return events;
}
