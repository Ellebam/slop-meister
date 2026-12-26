import {open, rename, unlink} from 'node:fs/promises';
import {constants} from 'node:fs';
import {join} from 'node:path';
import {randomUUID, createHash} from 'node:crypto';

export const SNAPSHOT_LIMIT = 512 * 1024;
// Version 2 adds the kinds model call, subagent and tool and the token count. A collector of another version is refused.
export const SNAPSHOT_VERSION = 2, TOKEN_LIMIT = 1e9, TOKEN_TOTAL_LIMIT = 1e12;
const TOKEN_TOOLS = ['claude', 'codex', 'antigravity'];
export const programNames=new Set(['bash','zsh','sh','node','python','python3','go','git','task','rg','cat','sed','ssh','curl','gh','op','npm','uv','slopmeister','claude','codex','agy','pytest']);
// The stages of a task in their order, as the slop timing reading names them.
export const STAGES = ['resume', 'frame', 'answer', 'plan-review', 'implement', 'proof', 'test-guide', 'tester', 'ship',
  'diff-review', 'fix-pass', 'accept', 'finalize'];
// The flavour words of an event. Only a word of these lists leaves a host, never the command or the path it came from.
export const stepNames = new Set(['merge', 'pull request', 'push', 'remove worktree', 'delete branch', 'vault commit']);
export const fileClasses = new Set(['code', 'test', 'document', 'config', 'data', 'image']);
export const modelName = value => typeof value === 'string' && /^[a-z0-9][a-z0-9.-]{0,63}$/.test(value) ? value : '';
const sessionName = value => typeof value === 'string' && /^[a-zA-Z0-9][a-zA-Z0-9_.-]{0,127}$/.test(value) ? value : '';
const word = (value, list) => list.includes(value) ? value : '';
const TIME_LIMIT = 1e11, ROUND_LIMIT = 1000;
// How many earlier sessions an expected finish rests on. The timing reading reads at most this many records.
export const SAMPLE_LIMIT = 10000, TODO_LIMIT = 200;
export const messageTypes=new Set(['status','dispatch','worker_done','merge_ready','escalation','handoff','decision_gate','question','heartbeat','launch','dispatch-request','plan-answer','pull-request','finished','done']);
const object = value => value !== null && typeof value === 'object' && !Array.isArray(value);
const label = value => typeof value === 'string' ? value.replace(/[\u0000-\u001f\u007f]/g, ' ').slice(0, 200) : '';
export const id = value => typeof value === 'string' && /^[\w:.-]{1,240}$/.test(value) ? value : '';
const stamp = value => typeof value === 'string' && Number.isFinite(Date.parse(value)) ? new Date(value).toISOString() : null;
// Orca reserves the access-request route under orca://bot/.
export const isBotId = value => typeof value === 'string' && /^[A-Za-z0-9_-]{1,128}$/.test(value) && value !== 'access-request';
export const SESSION_LIMIT = 200;
// A host name becomes the file <host>.json, so it is short and lowercase, and never the cursor file or a path.
export const isHost = value => typeof value === 'string' && /^[a-z][a-z0-9-]{0,30}$/.test(value) && value !== 'cursor';
// IKARUS_HOST names this host. Every install sets it, so no host has a built-in name.
export function localHost(env = process.env) {
  if (!isHost(env.IKARUS_HOST)) throw Error('Invalid IKARUS_HOST');
  return env.IKARUS_HOST;
}
// IKARUS_LABELS maps a host name to the name a person reads, as compact JSON. A host without a label reads as its name.
export function hostLabels(env = process.env) {
  const value = env.IKARUS_LABELS ? JSON.parse(env.IKARUS_LABELS) : {};
  if (!object(value) || !Object.entries(value).every(([host, text]) => isHost(host) && typeof text === 'string' && /^[^\u0000-\u001f\u007f]{1,40}$/.test(text))) throw Error('Invalid IKARUS_LABELS');
  return value;
}
export const hostLabel = (host, labels = {}) => Object.hasOwn(labels, host) ? labels[host] : host;
// A bot's icon: a small PNG as base64. Only a bot session carries one, and a value that is not a PNG within the limit reads as no icon.
export const ICON_LIMIT = 32 * 1024, ICON_SIDE = 256;
export const isIcon = value => {
  if (typeof value !== 'string' || value.length > Math.ceil(ICON_LIMIT / 3) * 4 || !/^[A-Za-z0-9+/]+={0,2}$/.test(value)) return false;
  // The first chunk of a PNG is IHDR, with the width and height. A small file can still claim a huge picture, so the size is bounded here too.
  const head = Buffer.from(value, 'base64').subarray(0, 24);
  return head.length === 24 && head.subarray(0, 8).equals(Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a])) && head.toString('latin1', 12, 16) === 'IHDR' &&
    [head.readUInt32BE(16), head.readUInt32BE(20)].every(side => side >= 1 && side <= ICON_SIDE);
};
// The revision follows the image bytes, so a changed image reaches the page without a code change.
export const isIconRevision = value => typeof value === 'string' && /^[a-f0-9]{12}$/.test(value);
export const iconRevision = value => createHash('sha256').update(value, 'base64').digest('hex').slice(0, 12);
const rows = (value, maximum) => { if (!Array.isArray(value) || value.length > maximum) throw Error('Snapshot row limit'); return value; };
const whole = (value, maximum) => Number.isSafeInteger(value) && value >= 0 && value <= maximum ? value : null;
const number = (value, maximum = Number.MAX_SAFE_INTEGER) => Number.isFinite(value) && value >= 0 && value <= maximum ? value : null;
const tokenUseOf = value => {
  if (!object(value)) return null;
  const out = {};
  for (const key of TOKEN_TOOLS) { const n = whole(value[key], TOKEN_TOTAL_LIMIT); if (n !== null && n > 0) out[key] = n; }
  return Object.keys(out).length ? out : null;
};
// The tasks a host harvested in the last day. A task the viewer cannot read makes the whole list unavailable, so a dropped task never reads as less work.
// A name or project slop withheld stays null; an empty project means no repository.
const finishedTask = task => {
  if (!object(task) || !['Claude Code', 'Codex', 'Antigravity'].includes(task.tool) || whole(task.start, TIME_LIMIT) === null || whole(task.end, TIME_LIMIT) === null ||
    task.end < task.start || whole(task.seconds, TIME_LIMIT) === null || (task.name !== null && !sessionName(task.name)) ||
    (task.project !== null && task.project !== '' && !sessionName(task.project))) return null;
  return {name: task.name, tool: task.tool, project: task.project, start: task.start, end: task.end, seconds: task.seconds, earlier: task.earlier === true};
};
const finishedList = value => {
  if (!object(value) || value.status !== 'read') return {status: value?.status === 'unavailable' ? 'unavailable' : 'off', tasks: []};
  const tasks = rows(value.tasks, 200).map(finishedTask);
  return tasks.includes(null) ? {status: 'unavailable', tasks: []} : {status: 'read', tasks};
};
const eventKinds = new Set(['launch', 'message', 'dispatch', 'plan answer', 'pull request', 'finished', 'request',
  'command', 'vault read', 'vault edit', 'file read', 'file edit', 'external tool', 'model call', 'subagent', 'tool', 'session start', 'session end']);
const statuses = new Set(['observed', 'requested', 'running', 'completed', 'failed', 'reported']);

export function validateSnapshot(input, host, {allowIconRef = false} = {}) {
  if (!object(input) || input.version !== SNAPSHOT_VERSION || !isHost(host) || input.host?.id !== host ||
    !id(input.epoch) || !Number.isSafeInteger(input.sequence) || input.sequence < 0) throw Error('Invalid snapshot identity');
  const prefix = value => { const valueId = id(value); if (!valueId.startsWith(host + ':')) throw Error('Invalid endpoint'); return valueId; };
  const sessions = rows(input.sessions, SESSION_LIMIT).map(session => {
    if (!object(session) || session.host !== host) throw Error('Invalid session');
    const isBot = session.id?.startsWith(host + ':bot:');
    const iconFields = isBot && isIcon(session.icon) ? {icon: session.icon, iconRevision: iconRevision(session.icon)}
      : isBot && allowIconRef && !Object.hasOwn(session, 'icon') && isIconRevision(session.iconRevision) ? {iconRevision: session.iconRevision} : {};
    const todoTotal = whole(session.todoTotal, TODO_LIMIT), todoDone = whole(session.todoDone, TODO_LIMIT);
    const hasTodo = todoTotal !== null && todoTotal > 0 && todoDone !== null && todoDone <= todoTotal;
    const tokenUse = tokenUseOf(session.tokenUse);
    return {id: prefix(session.id), host, ...Object.fromEntries(['name', 'tool', 'role', 'status', 'plot', 'mode', 'model', 'metadata']
      .map(key => [key, label(session[key])])), workspaceId: id(session.workspaceId), projectId: id(session.projectId), plotId: id(session.plotId),
      // Where the session stands in its task, who manages it and whether its turn is open. A value outside the fixed lists and bounds reads unknown.
      stage: word(session.stage, STAGES), stepStartedAt: whole(session.stepStartedAt, TIME_LIMIT), expectedFinishAt: whole(session.expectedFinishAt, TIME_LIMIT),
      rounds: whole(session.rounds, ROUND_LIMIT), startedAt: whole(session.startedAt, TIME_LIMIT), estimateSessions: whole(session.estimateSessions, SAMPLE_LIMIT),
      stepUsualSeconds: whole(session.stepUsualSeconds, TIME_LIMIT), stepUsualSessions: whole(session.stepUsualSessions, SAMPLE_LIMIT),
      todoDone: hasTodo ? todoDone : null, todoTotal: hasTodo ? todoTotal : null,
      manager: sessionName(session.manager), managerHost: isHost(session.managerHost) ? session.managerHost : '',
      turn: word(session.turn, ['open', 'quiet', 'ended', 'asks', 'approval']),
      ...iconFields,
      ...(isBot && isBotId(session.botId) ? {botId: session.botId} : {}),
      // A bot has no turn. The time of its last chat activity, in seconds, says whether it works.
      ...(isBot && whole(session.activeAt, TIME_LIMIT) ? {activeAt: whole(session.activeAt, TIME_LIMIT)} : {}),
      ...(tokenUse ? {tokenUse} : {})};
  });
  const contexts = rows(input.contexts, 200).map(context => {
    if (!object(context) || !['workspace', 'project', 'plot', 'vault', 'tool'].includes(context.kind)) throw Error('Invalid context');
    return {id: prefix(context.id), host, kind: context.kind, name: label(context.name), parent: id(context.parent),availability:context.availability==='unavailable'?'unavailable':'observed',
      agents: rows(context.agents, 200).map(prefix)};
  });
  const events = rows(input.events, 1000).map(event => {
    if (!object(event) || !eventKinds.has(event.kind)) throw Error('Invalid activity kind');
    const receiver = event.receiver === host ? host : prefix(event.receiver);
    return {id: prefix(event.id), sourceId: id(event.sourceId) || id(event.id), host, sender: prefix(event.sender), receiver,
      kind: event.kind, subject: event.kind[0].toUpperCase() + event.kind.slice(1),program:programNames.has(event.program)?event.program:null,
      exitCode:Number.isInteger(event.exitCode)&&event.exitCode>=0&&event.exitCode<=255?event.exitCode:null,
      rawType: messageTypes.has(event.rawType)||['CommandExecution','FileChange','Extension','tool_use','tool_result','usage','token_count','planner_response','process'].includes(event.rawType)?event.rawType:'unreported',
      status: statuses.has(event.status) ? event.status : 'reported', time: stamp(event.time), observedAt: stamp(event.observedAt),
      step: event.kind === 'command' && stepNames.has(event.step) ? event.step : null, github: event.kind === 'command' && event.github === true,
      fileClass: ['file read', 'file edit'].includes(event.kind) && fileClasses.has(event.fileClass) ? event.fileClass : null,
      reason: event.kind === 'session end' && event.reason === 'harvest' ? 'harvest' : null,
      tokens: event.kind === 'model call' ? number(Number.isInteger(event.tokens) ? event.tokens : null, TOKEN_LIMIT) : null,
      ...(event.kind === 'model call' && modelName(event.model) ? {model: modelName(event.model)} : {}),
      provenance:event.kind.startsWith('session ')?'Terminal inventory compared with the one before; why a session ended is not observed':event.kind==='model call'?'Native usage record; token count only, private payload omitted':event.kind==='vault read'&&event.rawType==='CommandExecution'?'Runtime read classification in an executed command; file-level outcome unavailable, private payload omitted':event.kind === 'message' || ['dispatch', 'plan answer', 'request', 'finished', 'pull request', 'launch'].includes(event.kind)
        ? 'Orca message metadata; reported event, not independent outcome proof'
        : 'Typed native event; reported status, private payload omitted'};
  });
  const source = input.host, resources = object(source.resources) ? source.resources : {}, activity = source.activity || {};
  const aliases = Object.fromEntries(Object.entries(object(input.aliases) ? input.aliases : {}).slice(0, 200)
    .map(([key, value]) => [prefix(key), prefix(value)]));
  return {version: SNAPSHOT_VERSION, epoch: input.epoch, sequence: input.sequence, sessions, contexts, events, aliases,
    host: {id: host, status: source.status === 'live'&&['terminals','runs','inbox'].every(key=>source.sources?.[key]===true) ? 'live' : 'partial', sampledAt: stamp(source.sampledAt),inventoryAt:stamp(source.inventoryAt),revision:/^[a-f0-9]{40}$/.test(source.revision)?source.revision:'unreleased',
      sources: Object.fromEntries(['terminals', 'runs', 'inbox'].map(key => [key, source.sources?.[key] === true])),
      coverage: 'Latest local Orca inbox page and supported native events; arbitrary shell effects unavailable',
      metadata: 'Host-local delivered metadata', truncated: source.truncated === true, gap: source.gap === true||source.sources?.terminals!==true||source.sources?.inbox!==true,
      // Only whether the timing reading worked and how many sessions it named.
      progress: {status: ['read', 'kept', 'unavailable'].includes(source.progress?.status) ? source.progress.status : 'off', sessions: number(source.progress?.sessions, 200) ?? 0},
      finished: finishedList(source.finished),
      activity: Object.fromEntries(['gaps', 'unavailable', 'dropped', 'bytesRead'].map(key => [key, number(activity[key])])),
      resources: {cpuPercent: number(resources.cpuPercent, 100), memoryUsed: number(resources.memoryUsed),
        memoryTotal: number(resources.memoryTotal), load: Array.isArray(resources.load) ? resources.load.slice(0, 3).map(value => number(value)) : []}}};
}

export async function readSnapshot(path, host) {
  const file = await open(path, constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK);
  try {
    const info = await file.stat();
    if (!info.isFile() || info.size > SNAPSHOT_LIMIT) throw Error('Invalid snapshot file');
    const buffer = Buffer.alloc(SNAPSHOT_LIMIT + 1), {bytesRead} = await file.read(buffer, 0, buffer.length, 0);
    if (bytesRead > SNAPSHOT_LIMIT) throw Error('Snapshot byte limit');
    return {...validateSnapshot(JSON.parse(buffer.subarray(0, bytesRead).toString('utf8')), host), receivedAt: info.mtimeMs};
  } finally { await file.close(); }
}

export async function publishSnapshot(directory, snapshot) {
  const value = validateSnapshot(snapshot, snapshot.host?.id), body = JSON.stringify(value);
  if (Buffer.byteLength(body) > SNAPSHOT_LIMIT) throw Error('Snapshot byte limit');
  const temporary = join(directory, `.${randomUUID()}.tmp`);
  const file = await open(temporary, constants.O_WRONLY | constants.O_CREAT | constants.O_EXCL | constants.O_NOFOLLOW, 0o640);
  try {
    await file.writeFile(body); await file.chmod(0o640); await file.close(); await rename(temporary, join(directory, value.host.id + '.json'));
  } catch (error) { await file.close().catch(() => {}); await unlink(temporary).catch(() => {}); throw error; }
  return Buffer.byteLength(body);
}
