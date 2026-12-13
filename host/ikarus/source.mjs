import {runChild} from './progress.mjs';
import {basename} from 'node:path';
import {readMetadata} from './metadata.mjs';
import {readActivities, READ_LIMIT} from './native-reader.mjs';
import {createTokenCache, readSessionTokens} from './token-reader.mjs';
import {messageTypes, id, isHost, localHost} from './snapshot.mjs';
import {dispatcherName, BOT_NAME, AGENT_TOOLS, botRows, botIcon, botIcons, chatActivity, botSessions} from './source-bots.mjs';

export {dispatcherName, botIcon, botIcons, chatActivity, botSessions};

const COMMANDS = {terminals: ['terminal', 'list'], runs: ['orchestration', 'run-list'], messages: ['orchestration', 'inbox'], bots: ['bot', 'list'], chats: ['bot', 'chats']};
const FIELDS = {terminals: 'terminals', runs: 'runs', messages: 'messages', bots: 'bots', chats: 'chats'}, IDENTITY = {terminals: 'handle', bots: 'name'};
// One bot's chats per visit, so many bots cannot hold up the other sources. A reading older than ten minutes is gone.
const CHATS_EVERY = 15000, CHATS_TIMEOUT = 6000, CHATS_OUTPUT = 256 * 1024, ACTIVITY_KEEP = 600000, RETAIN_TTL = 90000, BOT_RETAIN_TTL = 300000;
export const text = value => typeof value === 'string' ? value.replace(/[\u0000-\u001f\u007f]/g, ' ').slice(0, 200) : '';
const stamp = value => typeof value === 'string' && Number.isFinite(Date.parse(value)) ? new Date(value).toISOString() : null;
const OBSERVED = 'Delivered session files and confirmed launcher identity; model read from the session file';
const rows = value => Array.isArray(value) ? value.filter(x => x && typeof x === 'object') : [];
// A handle from a terminal on another machine, such as "term_<id> on <machine name>", names no local session.
const endpoint = (host, handle) => id(`${host}:${text(handle)}`) || `${host}:remote`;
// A message without a valid id cannot be named, so it is left out and counted instead of refusing the snapshot.
const projectMessages = (messages, host) => { const all = rows(messages).slice(0, 100).map(row => projectMessage(row, host)), events = all.filter(Boolean);
  return {events, dropped: all.length - events.length}; };

export function commandFor(host, source, platform = process.platform, bot) {
  if (!isHost(host) || !Object.hasOwn(COMMANDS, source)) throw Error('Unsupported read');
  if (!['linux', 'darwin'].includes(platform)) throw Error('Unsupported host platform');
  if (host !== localHost()) throw Error('Unsupported remote read');
  const args = [...COMMANDS[source], '--json'];
  if (source === 'messages') args.push('--full');
  if (source === 'chats') { if (!BOT_NAME.test(bot ?? '')) throw Error('Unsupported read'); args.push('--bot', bot); }
  if (source === 'runs' || source === 'messages') args.push('--limit', '100');
  return [platform === 'linux' ? '/usr/bin/orca-ide' : '/Applications/Orca.app/Contents/Resources/bin/orca', args];
}

export async function query(host, source, runner=runChild, signal, bot) {
  const [binary, args] = commandFor(host, source, undefined, bot), chats = source === 'chats';
  let value;
  const variants=source==='runs'?[[...args,'--full'],args]:[args];
  for(const variant of variants){
    try{const {stdout}=await runner(binary,variant,{timeout:chats?CHATS_TIMEOUT:10000,maxBuffer:chats?CHATS_OUTPUT:4*1024*1024,signal});value=JSON.parse(stdout);}
    catch(error){const diagnostic=(error.stderr||'')+(error.stdout||'');
      if(source==='runs'&&variant.includes('--full')&&/unknown|unsupported|unrecognized|unexpected/i.test(diagnostic)&&diagnostic.includes('--full'))continue;
      throw error;
    }
    if(source==='runs'&&variant.includes('--full')&&value.ok===false&&value.error?.code==='invalid_argument'&&String(value.error?.message).includes('--full'))continue;
    break;
  }
  if (value?.ok !== true || !value.result || typeof value.result !== 'object') throw Error('Invalid source response');
  const field=FIELDS[source];
  if(!Array.isArray(value.result[field]))throw Error('Invalid source rows');
  const identityField=IDENTITY[source]||'id';
  if(value.result[field].some(row=>!row||typeof row!=='object'||Array.isArray(row)||typeof row[identityField]!=='string'||!row[identityField]))throw Error('Invalid source row identity');
  return value.result;
}

export function projectMessage(message, host) {
  const eventId = id(`${host}:${text(message.id)}`); if (!eventId) return null;
  const rawType = text(message.type);
  const names = {question: 'request', launch: 'launch', dispatch: 'dispatch', 'dispatch-request': 'dispatch',
    'plan-answer': 'plan answer', 'pull-request': 'pull request', finished: 'finished', done: 'finished'};
  const mapped = Object.hasOwn(names, rawType) ? names[rawType] : null;
  const subject = text(message.subject);
  const labels = [['plan answer', /\b(?:plan answer|operator answer|approved plan|plan approved)\b/i],
    ['dispatch', /\bdispatch request\b/i], ['pull request', /\b(?:PR\s*#?\d+|pull request)\b/i],
    ['finished', /^(?:done|finished|completed)\b/i]];
  const reported = labels.find(([,pattern]) => pattern.test(subject))?.[0];
  return {id: eventId, host, kind: mapped || reported || 'message', rawType:messageTypes.has(rawType)?rawType:'',
    sender: endpoint(host, message.from_handle), receiver: endpoint(host, message.to_handle),
    subject: `Agent ${mapped || reported || 'message'}`, time: stamp(message.created_at),
    observedAt: new Date().toISOString(), provenance: reported && !mapped
      ? 'Label inferred from an explicit subject marker; report only, not verified approval, PR state or completion'
      : 'Orca inbox; reported event, not independent completion proof'};
}

export async function readHost(host, cursors = {}, options = {}) {
  const cache=options.metadataCache,now=Date.now(),cached=cache&&now>=cache.at&&now-cache.at<30000&&Array.isArray(cache.terminals?.terminals)&&Array.isArray(cache.runs?.runs);
  const results=[];
  // CLI startup has a measurable cost. Reuse only sanitized inventory and bound child concurrency.
  for(const source of ['terminals','runs','messages','bots']){
    try{results.push({status:'fulfilled',value:cached&&source!=='messages'?cache[source]:await (options.query||query)(host,source)});}
    catch{results.push({status:'rejected'});}
  }
  const [terminals,runs,messages,botList]=results;
  const sampledAt = new Date().toISOString();
  const t = terminals.status === 'fulfilled' ? terminals.value : null;
  const r = runs.status === 'fulfilled' ? runs.value : null;
  const m = messages.status === 'fulfilled' ? messages.value : null;
  const terminalsWithAgents = rows(t?.terminals).filter(terminal => typeof terminal.handle === 'string' && terminal.handle && typeof terminal.agentIdentity === 'string' && terminal.agentIdentity.trim()).slice(0,200);
  const scanTerminals = t ? terminalsWithAgents : rows(options.retainedTerminals?.terminals).filter(terminal => typeof terminal.handle === 'string' && terminal.handle && typeof terminal.agentIdentity === 'string' && terminal.agentIdentity.trim()).slice(0,200);
  const budget=options.budget ?? {remaining:READ_LIMIT};
  budget.events=options.nativeEvents; budget.eventBytes=undefined;
  const details = await readMetadata(host, scanTerminals.map(terminal => terminal.worktreePath), budget, options.workspaceMetadataCache);
  const buildSessions = list => list.map((terminal,index) => {
    const meta = details.items[index];
    return {...meta, id: `${host}:${text(terminal.handle)}`, host, workspace: terminal.worktreePath,
      name: text(basename(typeof terminal.worktreePath === 'string' ? terminal.worktreePath : '')) || 'unidentified terminal',
      tool: Object.hasOwn(AGENT_TOOLS, terminal.agentIdentity) ? AGENT_TOOLS[terminal.agentIdentity] : 'unknown',
      status: terminal.orphaned === true ? 'orphaned' : terminal.connected === true ? 'connected' : 'disconnected',
      observedAt: sampledAt};
  });
  const scanSessions = buildSessions(scanTerminals);
  // Keep the last good terminal list across transient orca-ide failures for the existing 90 s retain window; host.sources.terminals still reports false.
  const sessions = t || options.retainedTerminals ? scanSessions : [];
  const ownedRuns = rows(r?.runs).filter(run => typeof run.coordinator_handle === 'string' && run.coordinator_handle);
  const aliases = Object.fromEntries(ownedRuns.map(run => [`${host}:run:${text(run.id)}`, `${host}:${text(run.coordinator_handle)}`]));
  const activity = await readActivities(scanSessions, cursors, {...options,budget});
  for (const session of sessions) { const fact = activity.facts[session.id]; if (!fact) continue;
    session.nativeId = fact.nativeId; session.turn = fact.turn; if (fact.mode && session.mode === 'unknown') session.mode = fact.mode;
    if (Number.isSafeInteger(fact.startedAt) && fact.startedAt > 0) session.startedAt = fact.startedAt;
    if (fact.todoTotal > 0) { session.todoDone = fact.todoDone; session.todoTotal = fact.todoTotal; }
    if (fact.model) { session.model = fact.model; session.metadata = OBSERVED; } }
  const inbox = options.messageEvents ? {events: options.messageEvents, dropped: options.messageDropped ?? 0} : projectMessages(m?.messages, host);
  const events = [...inbox.events, ...activity.events];
  activity.coverage.dropped += inbox.dropped;
  const failed = [['terminals',t],['runs',r],['inbox',m]].filter(([,v]) => !v).map(([k]) => k);
  if (rows(r?.runs).some(run=>!Object.hasOwn(run,'coordinator_handle'))) failed.push('run ownership');
  if(activity.coverage.unavailable>0)failed.push('native sessions');
  const metadataCache=t&&r?{at:cached?cache.at:now,
    terminals:{terminals:terminalsWithAgents.map(terminal=>Object.fromEntries(['handle','worktreePath','agentIdentity','connected','orphaned'].map(key=>[key,terminal[key]]))),truncated:t.truncated===true||rows(t.terminals).length>200},
    runs:{runs:rows(r.runs).slice(0,200).map(run=>({id:run.id,...(Object.hasOwn(run,'coordinator_handle')?{coordinator_handle:run.coordinator_handle}:{})})),nextCursor:r.nextCursor},
    bots:botRows(botList.status==='fulfilled'?botList.value:null)}:null;
  // A failed bot read only leaves the bots out. Bots are no source of work.
  const botValue = botList.status === 'fulfilled' ? botList.value : null;
  const tok = await readSessionTokens(sessions, botValue, {...options, budget, cursors: activity.cursors});
  for (const session of sessions) { const u = tok.sessions.get(session.id); if (u) session.tokenUse = u; }
  activity.coverage.bytesRead += tok.bytesRead;
  const bots = botSessions(botValue, host, sampledAt, await botIcons(botValue, options), options.botActivity, undefined, tok.bots);
  return {sessions, bots, events, aliases, cursors: activity.cursors, metadataCache, inventoryComplete: Boolean(t) && t.truncated !== true && rows(t.terminals).length <= 200, host: {id: host, status: failed.length ? 'partial' : 'live', sampledAt,inventoryAt:new Date(options.inventoryAt??metadataCache?.at??now).toISOString(),
    sources: {terminals: Boolean(t), runs: Boolean(r), inbox: Boolean(m)},
    activity: activity.coverage,
    coverage: failed.length ? `Unavailable: ${failed.join(', ')}` : 'Latest inbox page only; all message sources not verified',
    truncated: Boolean(t?.truncated || rows(t?.terminals).length>200 || r?.nextCursor || rows(r?.runs).length>=100 || m?.truncated || rows(m?.messages).length >= 100),
    excludedTerminals: rows(t?.terminals).length - terminalsWithAgents.length,
    metadata: details.status}};
}

// Keep only the same checked inventory fields as the one-shot cache, and projected message events.
export function sourceReader(host, options = {}) {
  const cache = new Map(), retained = new Map(), attempted = new Map(), inFlight = new Set(), tokenCache = createTokenCache();
  const order = ['terminals', 'runs', 'messages', 'bots', 'chats'], coreOrder = ['terminals', 'runs', 'messages'], botOrder = ['bots', 'chats'], activity = new Map();
  let next = 0, coreNext = 0, botNext = 0, chatNext = 0;
  const clock = options.clock ?? Date.now;
  const due = (source, now) => !inFlight.has(source) && (!attempted.has(source) || now - attempted.get(source) >= ({messages: 2000, chats: CHATS_EVERY}[source] ?? 10000));
  const current = source => { const item = cache.get(source), age = clock() - item?.at;
    if (!item || age < 0 || age >= 30000) throw Error('Source unavailable'); return item; };
  const retainedTerminals = () => { const item = retained.get('terminals'), age = clock() - item?.at;
    return item && age >= 0 && age < RETAIN_TTL ? item.data : null; };
  // Retain the last good bot list across transient orca bot list failures/timeouts so bots never vanish while workers stay.
  const retainedBots = () => { const item = retained.get('bots'), age = clock() - item?.at;
    return item && age >= 0 && age < BOT_RETAIN_TTL ? item.data : null; };
  const runList = async (list, getNext, setNext, yieldFor) => {
    for (let n = 0, first = getNext(); n < list.length; n++) {
      const index = (first + n) % list.length, source = list[index], now = clock();
      if (!due(source, now)) continue;
      attempted.set(source, now); setNext((index + 1) % list.length);
      if (source === 'chats') {
        const names = rows((cache.get('bots')?.data ?? retainedBots())?.bots).filter(bot => !bot.server && BOT_NAME.test(bot.name ?? '')).map(bot => bot.name);
        if (!names.length || yieldFor.some(other => due(other, now))) continue;
        const name = names[chatNext++ % names.length];
        inFlight.add(source);
        try { const at = chatActivity(await (options.query ?? query)(host, 'chats', undefined, options.signal, name), now);
          if (at === null) activity.delete(name); else activity.set(name, {at: now, activeAt: at}); } catch { activity.delete(name); }
        finally { inFlight.delete(source); }
        return true;
      }
      inFlight.add(source);
      try {
        const value = await (options.query ?? query)(host, source, undefined, options.signal);
        let data;
        if (source === 'terminals') data = {terminals: rows(value.terminals).slice(0, 200).map(row =>
          Object.fromEntries(['handle', 'worktreePath', 'agentIdentity', 'connected', 'orphaned'].map(key => [key, row[key]]))),
          truncated: value.truncated === true || rows(value.terminals).length > 200};
        else if (source === 'runs') data = {runs: rows(value.runs).slice(0, 200).map(row => ({id: row.id, ...(Object.hasOwn(row, 'coordinator_handle') ? {coordinator_handle: row.coordinator_handle} : {})})), nextCursor: Boolean(value.nextCursor)};
        else if (source === 'bots') data = botRows(value);
        else data = {...projectMessages(value.messages, host), truncated: rows(value.messages).length >= 100};
        cache.set(source, {at: now, data});
        if (source === 'terminals' || source === 'bots') retained.set(source, {at: now, data});
      } catch { cache.delete(source); }
      finally { inFlight.delete(source); }
      return true;
    }
    return false;
  };
  return {
    get initialized() { return attempted.size === order.length; },
    refresh: () => runList(order, () => next, v => { next = v; }, ['terminals', 'runs', 'bots']),
    refreshCore: () => runList(coreOrder, () => coreNext, v => { coreNext = v; }, []),
    refreshBots: () => runList(botOrder, () => botNext, v => { botNext = v; }, ['bots']),
    inputs() {
      let messages = {events: [], dropped: 0}, inventoryAt = clock();
      try { messages = current('messages').data; } catch { /* Missing input remains unavailable. */ }
      try { inventoryAt = current('terminals').at; } catch { /* No confirmed inventory. */ }
      const botActivity = new Map([...activity].filter(([, item]) => clock() - item.at >= 0 && clock() - item.at < ACTIVITY_KEEP).map(([name, item]) => [name, item.activeAt]));
      return {metadataCache: null, messageEvents: messages.events, messageDropped: messages.dropped, inventoryAt, botActivity, tokenCache,
        retainedTerminals: retainedTerminals(),
        query: async (_host, source) => {
          let item;
          try { item = current(source).data; }
          catch (err) {
            if (source === 'bots') { const kept = retainedBots(); if (kept) return kept; }
            throw err;
          }
          return source === 'messages' ? {messages: [], truncated: item.truncated} : item;
        }};
    }
  };
}
