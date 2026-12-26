import {runChild} from './progress.mjs';
import {dirname, join} from 'node:path';
import {open, mkdtemp, readFile, writeFile, realpath, rm} from 'node:fs/promises';
import {constants} from 'node:fs';
import {homedir, tmpdir} from 'node:os';
import {isBotId, isIcon, ICON_LIMIT} from './snapshot.mjs';

export const BOT_NAME = /^[A-Za-z][A-Za-z0-9_-]{0,63}$/;
// IKARUS_DISPATCHER names the dispatcher bot. The other Orca bots of its host report to it. Without it no bot leads.
export function dispatcherName(env = process.env) {
  if (!env.IKARUS_DISPATCHER) return '';
  if (!BOT_NAME.test(env.IKARUS_DISPATCHER)) throw Error('Invalid IKARUS_DISPATCHER');
  return env.IKARUS_DISPATCHER;
}
export const AGENT_TOOLS = {claude: 'Claude Code', codex: 'Codex', antigravity: 'Antigravity'};
const rows = value => Array.isArray(value) ? value.filter(x => x && typeof x === 'object') : [];

// Only the bots of this host. A bot listed with a server runs on a paired host, which reports it itself.
export const botRows = value => ({bots: rows(value?.bots).slice(0, 50).map(row => Object.fromEntries(['id', 'name', 'agent', 'paused', 'server'].map(key => [key, row[key]])))});

// A bot's Orca image is a 512 px PNG of up to half a megabyte. The Mac shrinks it to a small icon with its own sips tool, and only when the file changed.
// The folder is the lowercase registered name, never a scan of the bots folder. A missing or unusable image reads as no icon.
const PNG = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]), ICON_SOURCE_LIMIT = 4 * 1024 * 1024, ICON_PIXELS = 96, iconCache = new Map();

async function sips(bytes, signal) {
  const directory = await mkdtemp(join(tmpdir(), '.ikarus-icon-')), source = join(directory, 'source.png'), target = join(directory, 'icon.png');
  try { await writeFile(source, bytes); await runChild('/usr/bin/sips', ['-Z', String(ICON_PIXELS), '--out', target, source], {timeout: 10000, maxBuffer: 65536, signal}); return await readFile(target); }
  finally { await rm(directory, {recursive: true, force: true}); }
}

export async function botIcon(name, options = {}) {
  const home = options.botHome ?? join(homedir(), '.orca/bots'), path = join(home, name.toLowerCase(), 'avatar.png');
  let file;
  try {
    // O_NOFOLLOW guards the file only, so a linked bot folder must not lead out of the bots folder either.
    if (await realpath(dirname(path)) !== join(await realpath(home), name.toLowerCase())) return null;
    file = await open(path, constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK);
    const info = await file.stat(), key = `${info.mtimeMs}:${info.size}`, cached = iconCache.get(path);
    if (!info.isFile() || info.size > ICON_SOURCE_LIMIT) return null;
    if (cached?.key === key) return cached.icon;
    const resize = options.resize ?? (process.platform === 'darwin' ? sips : null);
    const bytes = await file.readFile(), small = resize && bytes.subarray(0, 8).equals(PNG) ? await resize(bytes, options.signal) : null, icon = small && small.length <= ICON_LIMIT ? small.toString('base64') : null;
    const valid = icon && isIcon(icon) ? icon : null;
    iconCache.set(path, {key, icon: valid}); return valid;
  } catch { return null; } finally { await file?.close(); }
}

export async function botIcons(value, options = {}) {
  const names = rows(value?.bots).filter(bot => !bot.server && typeof bot.name === 'string' && BOT_NAME.test(bot.name)).slice(0, 50).map(bot => bot.name), icons = new Map();
  for (const name of names) { if (options.signal?.aborted) break; const icon = await botIcon(name, options); if (icon) icons.set(name, icon); }
  return icons;
}

// The chats carry what the owner asked and the bot said. Only the time of the latest activity leaves, in whole seconds and never later than now.
export function chatActivity(value, now) {
  const times = rows(value?.chats).map(chat => chat.lastActivityAt).filter(at => Number.isSafeInteger(at) && at > 0);
  return times.length ? Math.floor(Math.min(Math.max(...times), now) / 1000) : null;
}

export function botSessions(value, host, observedAt, icons = new Map(), activity = new Map(), lead = dispatcherName(), tokens = new Map()) {
  const bots = rows(value?.bots).filter(bot => !bot.server && typeof bot.name === 'string' && BOT_NAME.test(bot.name)).slice(0, 50);
  const dispatcher = Boolean(lead) && bots.some(bot => bot.name === lead);
  return bots.map(bot => ({id: `${host}:bot:${bot.name}`, host, name: bot.name, tool: AGENT_TOOLS[bot.agent] || 'unknown',
    role: dispatcher && bot.name === lead ? 'dispatcher' : 'bot', status: bot.paused === true ? 'disconnected' : 'connected', plot: 'bots', observedAt,
    ...(isBotId(bot.id) ? {botId: bot.id} : {}),
    ...(icons.has(bot.name) ? {icon: icons.get(bot.name)} : {}), ...(activity.has(bot.name) ? {activeAt: activity.get(bot.name)} : {}),
    ...(tokens.has(bot.name) ? {tokenUse: tokens.get(bot.name)} : {}),
    ...(dispatcher && bot.name !== lead ? {manager: lead, managerHost: host} : {})}));
}
