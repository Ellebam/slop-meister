// What the session files, the timing reading and the terminal inventory say about a session itself. These functions read no file.
import {modelName, TODO_LIMIT} from './snapshot.mjs';

// A turn that is open without a record for this long reads quiet.
export const QUIET = 300000, CHANGE_LIMIT = 50;
// A background command counts for at most an hour, so a lost end notice cannot keep a session working. Only its short id is kept.
export const BACKGROUND = 3600000;
// Only a notice with a final status ends a command; a notice that it waits for input does not. The search reads only the start of the text, so a long record cannot block the scan.
const TASK = /^[A-Za-z0-9]{1,32}$/, NOTICE = 2048, ENDED_TASK = /^\s*<task-notification>\s*<task-id>([A-Za-z0-9]{1,32})<\/task-id>[^]*?<status>(?:completed|failed|killed|stopped)<\/status>/;
const finished = (facts, text) => { const id = typeof text === 'string' && ENDED_TASK.exec(text.slice(0, NOTICE))?.[1]; if (id && facts.bg) delete facts.bg[id]; };
// The background commands that still count at a time. Expired ones leave the saved facts.
export const liveTasks = (bg, now) => Object.fromEntries(Object.entries(bg && typeof bg === 'object' ? bg : {}).filter(([id, t]) => TASK.test(id) && Number.isFinite(t) && now - t < BACKGROUND));
const AHEAD = 60000, TOOLS = {'Claude Code': 'claude', Codex: 'codex', Antigravity: 'agy'}, HARVEST = new Set(['merge', 'remove worktree', 'delete branch']);

// An ended turn asks the operator when its last line ends with a question mark, or when it carries the label of an opening or closing handoff.
// Plan and halt messages end with an instruction, not a question, so the labels catch them.
const asks = text => typeof text === 'string' && (/\*\*Your (call|move)\*\*/.test(text) || /\?[\s*_`~]*$/.test(text));
const said = blocks => Array.isArray(blocks) ? blocks.filter(block => block?.type === 'text').map(block => block.text).join('\n') : '';
// Bounded checklist integer counts from Claude TodoWrite or Codex update_plan. Step text is never read or stored.
const todoCounts = list => {
  if (!Array.isArray(list) || !list.length || list.length > TODO_LIMIT) return null;
  let done = 0, total = 0;
  for (const item of list) { if (item && typeof item === 'object' && typeof item.status === 'string') { total++; if (item.status === 'completed' || item.status === 'done') done++; } }
  return total > 0 ? {done, total} : null;
};
const noteTodo = (facts, list) => { const todo = todoCounts(list); if (todo) { facts.todoDone = todo.done; facts.todoTotal = todo.total; } };

// A turn can end with thinking only after a tool call. Its answer is then the text before that call, so an open turn whose last text asks reads asking.
// The saved facts keep the turn word between scans, so this survives a scan between the text and the end.
// A first scan notes the last records of the file twice. A record without text at the time of the last record keeps a turn that already asks.
const open = (facts, text, again) => text ? asks(text) ? 'asking' : 'open' : facts.turn === 'asking' || again && facts.turn === 'asks' ? 'asking' : 'open';

// One record of a session file. It gives the model name, its time and whether the turn is open, ended or asks the operator. No text is kept.
export function noteRecord(record, facts, main = true, now = Date.now()) {
  const at = Date.parse(record?.timestamp ?? record?.created_at), type = record?.type, payload = record?.payload;
  if (!Number.isFinite(at) || at > now + AHEAD) return;
  if (!(at <= facts.at)) facts.at = at;
  // The file of a subagent says only that the session is not quiet. The end of a file is read before its backlog, so an older record changes nothing.
  if (!main || at < facts.main) return;
  const again = at === facts.main;
  facts.main = at;
  if (type === 'assistant') { facts.model = modelName(record.message?.model) || facts.model;
    const blocks = record.message?.content, turn = open(facts, said(blocks), again);
    facts.turn = record.message?.stop_reason !== 'end_turn' ? turn : turn === 'asking' ? 'asks' : 'ended';
    if (Array.isArray(blocks)) for (const block of blocks) if (block?.type === 'tool_use' && block.name === 'TodoWrite') noteTodo(facts, block.input?.todos); }
  else if (type === 'user' && record.isMeta !== true && record.isCompactSummary !== true) {
    const blocks = record.message?.content, task = record.toolUseResult?.backgroundTaskId; finished(facts, blocks);
    if (typeof task === 'string' && TASK.test(task)) facts.bg = Object.fromEntries([...Object.entries(liveTasks(facts.bg, at)), [task, at]].slice(-20));
    if (typeof record.permissionMode === 'string') facts.turn = 'open';
    else if (Array.isArray(blocks) && blocks.some(block => block?.type === 'tool_result')) facts.turn = open(facts, '', again);
  // The duration record follows the last answer of a turn and keeps what that answer said.
  } else if (type === 'system' && record.subtype === 'turn_duration') facts.turn = facts.turn === 'asks' || facts.turn === 'asking' ? 'asks' : 'ended';
  else if (type === 'queue-operation' && record.operation === 'enqueue') finished(facts, record.content);
  else if (type === 'turn_context') facts.model = modelName(payload?.model) || facts.model;
  else if (type === 'event_msg' && payload?.type === 'task_started') facts.turn = 'open';
  else if (type === 'event_msg' && payload?.type === 'task_complete') facts.turn = asks(payload.last_agent_message) ? 'asks' : 'ended';
  else if (type === 'event_msg' && payload?.type === 'turn_aborted') facts.turn = 'ended';
  else if (type === 'event_msg' && payload?.type === 'plan_update') noteTodo(facts, payload.plan);
  else if (type === 'response_item' && (payload?.type === 'function_call' || payload?.type === 'custom_tool_call') &&
    typeof payload.name === 'string' && (payload.name === 'update_plan' || payload.name.endsWith('.update_plan'))) {
    let parsed = payload.arguments ?? payload.input;
    if (typeof parsed === 'string') try { parsed = JSON.parse(parsed); } catch { parsed = null; }
    noteTodo(facts, parsed?.plan);
  } else if (type === 'USER_INPUT' || type === 'SYSTEM_MESSAGE') facts.turn = 'open';
  else if (type === 'GENERIC') facts.turn = open(facts, '', again);
  else if (type === 'PLANNER_RESPONSE') {
    facts.model = modelName(record.model) || facts.model;
    const calls = Array.isArray(record.tool_calls) ? record.tool_calls : [], turn = open(facts, record.content, again);
    facts.turn = calls.length ? turn : turn === 'asking' ? 'asks' : 'ended';
    for (const call of calls) if (call?.name === 'update_steps') {
      let steps = call.args?.steps;
      if (typeof steps === 'string') try { steps = JSON.parse(steps); } catch { steps = null; }
      noteTodo(facts, steps);
    }
  }
}

// A session with a tool call that still runs is not quiet, however long the call takes. A turn that ended while its own background command runs still works.
export const turnWord = (facts, running, now = Date.now()) => {
  const bg = Object.keys(liveTasks(facts.bg, now)).length > 0, turn = facts.turn === 'ended' && bg ? 'open' : facts.turn;
  return turn === 'ended' || turn === 'asks' ? turn : turn !== 'open' && turn !== 'asking' ? '' : !running && !bg && Number.isFinite(facts.at) && now - facts.at > QUIET ? 'quiet' : 'open'; };

// A row of the timing reading belongs to the one session with its folder name and tool. Two sessions with one name cannot be told apart: both read unknown.
export function joinProgress(sessions, rows, freeform = null) {
  const byKey = new Map();
  // An orphaned terminal holds no live session, so it cannot take a stage or make a live copy ambiguous.
  for (const session of sessions) { if (session.status === 'orphaned') continue; const key = TOOLS[session.tool] + ':' + session.name; byKey.set(key, byKey.has(key) ? null : session); }
  for (const row of rows) {
    const session = byKey.get(row.tool + ':' + row.name);
    if (!session) continue;
    // The manager saved at launch wins. The reading's manager comes from the kickoff text, so it only fills a gap.
    if (row.manager && !session.manager) Object.assign(session, {manager: row.manager, managerHost: row.managerHost});
    if (row.state !== 'known') continue;
    const startedAt = row.startedAt ?? (Number.isSafeInteger(session.startedAt) && session.startedAt > 0 ? session.startedAt : null);
    Object.assign(session, {stage: row.stage, stepStartedAt: row.stepStartedAt, expectedFinishAt: row.expectedFinishAt, rounds: row.extraRounds,
      startedAt, estimateSessions: row.estimateSessions,
      stepUsualSeconds: row.stepUsualSeconds, stepUsualSessions: row.stepUsualSessions});
    // Only a session that follows the spine has a known row.
    if (session.mode === 'unknown') session.mode = 'spine';
  }
  if (freeform && typeof freeform === 'object') for (const session of sessions) {
    if (session.status !== 'connected' || session.mode !== 'freeform' || session.stage || session.todoTotal > 0) continue;
    if (!Number.isSafeInteger(session.startedAt) || session.startedAt <= 0 || session.expectedFinishAt) continue;
    const tool = TOOLS[session.tool];
    const med = (session.plot && freeform.byPlot?.[session.plot]) || (tool && freeform.byTool?.[tool]) || freeform.fleet || null;
    if (med && Number.isSafeInteger(med.medianSeconds) && med.medianSeconds > 0 && Number.isSafeInteger(med.sessions) && med.sessions > 0) {
      session.expectedFinishAt = session.startedAt + med.medianSeconds;
      session.estimateSessions = med.sessions;
    }
  }
}

// A session starts or ends when two complete inventories in a row differ. A failed or cut inventory compares nothing and keeps the one before.
export function compareInventory(previous, sessions, events, complete, host, now = Date.now()) {
  const before = previous !== null && typeof previous === 'object' && !Array.isArray(previous) ? previous : null;
  if (!complete) return {inventory: before, events: []};
  const steps = new Set(events.filter(event => HARVEST.has(event.step)).map(event => event.sender));
  // An end after harvest steps or in the last stage reads as a harvest. Why any other session ended is not known.
  const inventory = Object.fromEntries(sessions.map(session => [session.id, steps.has(session.id) || before?.[session.id] === 'steps' ? 'steps' :
    session.stage === 'finalize' ? 'finalize' : 'open']));
  if (!before) return {inventory, events: []};
  const time = new Date(now).toISOString();
  const event = (id, kind, mark, extra) => ({id: `${id}:${mark}:${now}`, host, sender: id, receiver: host, kind, status: 'observed', time, observedAt: time, ...extra});
  return {inventory, events: [
    ...sessions.filter(session => !Object.hasOwn(before, session.id)).slice(0, CHANGE_LIMIT).map(session => event(session.id, 'session start', 'start')),
    ...Object.keys(before).filter(id => !Object.hasOwn(inventory, id)).slice(0, CHANGE_LIMIT)
      .map(id => event(id, 'session end', 'end', before[id] === 'open' ? {} : {reason: 'harvest'}))]};
}
