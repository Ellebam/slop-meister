// What the session files, the timing reading and the terminal inventory say about a session itself. These functions read no file.
import {modelName} from './snapshot.mjs';

// A turn that is open without a record for this long reads quiet.
export const QUIET = 300000, CHANGE_LIMIT = 50;
// A background command counts for at most an hour, so a lost end notice cannot keep a session working. Only its short id is kept.
export const BACKGROUND = 3600000;
// Only a notice with a final status ends a command; a notice that it waits for input does not. The search reads only the start of the text, so a long record cannot block the scan.
const TASK = /^[A-Za-z0-9]{1,32}$/, NOTICE = 2048, ENDED_TASK = /^\s*<task-notification>\s*<task-id>([A-Za-z0-9]{1,32})<\/task-id>[^]*?<status>(?:completed|failed|killed|stopped)<\/status>/;
const finished = (facts, text) => { const id = typeof text === 'string' && ENDED_TASK.exec(text.slice(0, NOTICE))?.[1]; if (id && facts.bg) delete facts.bg[id]; };
// The background commands that still count at a time. Expired ones leave the saved facts.
export const liveTasks = (bg, now) => Object.fromEntries(Object.entries(bg && typeof bg === 'object' ? bg : {}).filter(([id, t]) => TASK.test(id) && Number.isFinite(t) && now - t < BACKGROUND));
const AHEAD = 60000, TOOLS = {'Claude Code': 'claude', Codex: 'codex'}, HARVEST = new Set(['merge', 'remove worktree', 'delete branch']);

// An ended turn asks the operator when its last line ends with a question mark, or when it carries the label of an opening or closing handoff.
// Plan and halt messages end with an instruction, not a question, so the labels catch them.
const asks = text => typeof text === 'string' && (/\*\*Your (call|move)\*\*/.test(text) || /\?[\s*_`~]*$/.test(text));
const said = blocks => Array.isArray(blocks) ? blocks.filter(block => block?.type === 'text').map(block => block.text).join('\n') : '';

// A turn can end with thinking only after a tool call. Its answer is then the text before that call, so an open turn whose last text asks reads asking.
// The saved facts keep the turn word between scans, so this survives a scan between the text and the end.
// A first scan notes the last records of the file twice. A record without text at the time of the last record keeps a turn that already asks.
const open = (facts, text, again) => text ? asks(text) ? 'asking' : 'open' : facts.turn === 'asking' || again && facts.turn === 'asks' ? 'asking' : 'open';

// One record of a session file. It gives the model name, its time and whether the turn is open, ended or asks the operator. No text is kept.
export function noteRecord(record, facts, main = true, now = Date.now()) {
  const at = Date.parse(record?.timestamp), type = record?.type, payload = record?.payload;
  if (!Number.isFinite(at) || at > now + AHEAD) return;
  if (!(at <= facts.at)) facts.at = at;
  // The file of a subagent says only that the session is not quiet. The end of a file is read before its backlog, so an older record changes nothing.
  if (!main || at < facts.main) return;
  const again = at === facts.main;
  facts.main = at;
  if (type === 'assistant') { facts.model = modelName(record.message?.model) || facts.model;
    const turn = open(facts, said(record.message?.content), again); facts.turn = record.message?.stop_reason !== 'end_turn' ? turn : turn === 'asking' ? 'asks' : 'ended'; }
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
}

// A session with a tool call that still runs is not quiet, however long the call takes. A turn that ended while its own background command runs still works.
export const turnWord = (facts, running, now = Date.now()) => {
  const bg = Object.keys(liveTasks(facts.bg, now)).length > 0, turn = facts.turn === 'ended' && bg ? 'open' : facts.turn;
  return turn === 'ended' || turn === 'asks' ? turn : turn !== 'open' && turn !== 'asking' ? '' : !running && !bg && Number.isFinite(facts.at) && now - facts.at > QUIET ? 'quiet' : 'open'; };

// A row of the timing reading belongs to the one session with its folder name and tool. Two sessions with one name cannot be told apart: both read unknown.
export function joinProgress(sessions, rows) {
  const byKey = new Map();
  // An orphaned terminal holds no live session, so it cannot take a stage or make a live copy ambiguous.
  for (const session of sessions) { if (session.status === 'orphaned') continue; const key = TOOLS[session.tool] + ':' + session.name; byKey.set(key, byKey.has(key) ? null : session); }
  for (const row of rows) {
    const session = byKey.get(row.tool + ':' + row.name);
    if (!session) continue;
    // The manager saved at launch wins. The reading's manager comes from the kickoff text, so it only fills a gap.
    if (row.manager && !session.manager) Object.assign(session, {manager: row.manager, managerHost: row.managerHost});
    if (row.state !== 'known') continue;
    Object.assign(session, {stage: row.stage, stepStartedAt: row.stepStartedAt, expectedFinishAt: row.expectedFinishAt, rounds: row.extraRounds,
      startedAt: row.startedAt, estimateSessions: row.estimateSessions});
    // Only a session that follows the spine has a known row.
    if (session.mode === 'unknown') session.mode = 'spine';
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
