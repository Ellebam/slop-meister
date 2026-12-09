import {lstat} from 'node:fs/promises';
import {readSnapshot, isHost, hostLabel} from './snapshot.mjs';
import {join} from 'node:path';

const CONTEXT_LIMIT=200;
// The page shows the last minutes. Each host keeps its own events, so one busy host cannot push out the other.
export const EVENT_AGE = 180000, EVENT_LIMIT = 2000;
// An event dated further ahead than this comes from a wrong clock and is not kept.
const AHEAD = 60000;
// A host silent this long is marked unavailable, while its last known agents, contexts and aliases stay visible as stale until fresh data returns.
export const HOST_AGE = 300000;

// A host's role is viewer for the host that runs this service and sender for a host that sends to it. The page draws each role in its own tone.
export function emptyState(hosts = [], labels = {}, viewer = '') {
  return {sessions: [], contexts: [], events: [], aliases: {}, sampledAt: null, gap: true,
    hosts: hosts.map(id => ({id, label: hostLabel(id, labels), role: id === viewer ? 'viewer' : 'sender', status: 'unavailable', gap: true, coverage: 'No host-local snapshot received'}))};
}

export class LiveState {
  // The deploy names every sender, so a sender that never sent reads unavailable. The viewer host is always there, and a viewer alone is one machine.
  constructor({host, senders = [], labels = {}} = {}) {
    if (!isHost(host) || !Array.isArray(senders) || !senders.every(isHost) || new Set([...senders, host]).size !== senders.length + 1) throw Error('Invalid host list');
    this.names = [...senders, host]; this.viewer = host; this.labels = labels; this.hosts = new Map(); this.events = new Map(this.names.map(host => [host, new Map()])); this.previous = new Map(); this.files = new Map(); this.version=0; this.sequence=0; }
  // Each stored or changed event gets a rising number. A stream sends an event again only when its number is new.
  keep(host, incoming, now) {
    const events = this.events.get(host);
    for (const event of incoming) {
      const at = Date.parse(event.time), known = events.get(event.id);
      if (!(now - at <= EVENT_AGE && at - now <= AHEAD) || known && known.status === event.status && known.time === event.time) continue;
      events.delete(event.id); events.set(event.id, {...event, sequence: ++this.sequence});
    }
  }
  prune(now = Date.now()) {
    for (const events of this.events.values()) {
      for (const [id, event] of events) if (now - Date.parse(event.time) > EVENT_AGE) events.delete(id);
      while (events.size > EVENT_LIMIT) events.delete(events.keys().next().value);
    }
  }
  apply(snapshot, now = Date.now()) {
    const host = snapshot.host.id, old = this.previous.get(host);
    // A resent batch arrives fresh with its old sample, so freshness counts from the earlier of receipt and sample time.
    const sampledAt = Date.parse(snapshot.host.sampledAt);
    const seenAt = Number.isFinite(sampledAt) ? Math.min(snapshot.receivedAt, sampledAt) : snapshot.receivedAt;
    const fresh = now - seenAt <= 25000 && now >= snapshot.receivedAt && seenAt <= now + AHEAD;
    const sameEpoch = old?.epoch === snapshot.epoch, expired = now - seenAt > HOST_AGE;
    if (sameEpoch && snapshot.sequence === old.sequence && old.fresh === fresh && old.expired === expired) return;
    if (sameEpoch && snapshot.sequence < old.sequence) { this.missing(host, now); return; }
    // A gap marks the host. It deletes nothing: what arrived stays until it is old.
    const continuous = fresh && sameEpoch && old.fresh && !snapshot.host.gap && snapshot.sequence === old.sequence + 1;
    this.keep(host, snapshot.events, now); this.prune(now);
    const last = this.hosts.get(host), missingInventory = !snapshot.host.sources.terminals;
    const sessions = missingInventory && last ? last.sessions.map(session => ({...session, status: 'stale'})) : snapshot.sessions;
    const contexts = new Map(snapshot.contexts.map(item => [item.id, item]));
    if (missingInventory && last) for (const item of last.contexts) if (!contexts.has(item.id)) contexts.set(item.id, {...item, availability: 'unavailable'});
    const truncated = snapshot.host.truncated || contexts.size > CONTEXT_LIMIT || missingInventory && last?.host.truncated === true;
    const aliases = missingInventory && last && !Object.keys(snapshot.aliases).length ? last.aliases : snapshot.aliases;
    const staleSince = fresh ? null : (old?.staleSince ?? (Number.isFinite(seenAt) ? new Date(seenAt).toISOString() : null));
    // Keep the last known sessions, contexts and aliases visible across an outage and mark them stale until fresh data returns.
    this.hosts.set(host, {...snapshot, events: [], contexts: [...contexts.values()].slice(0, CONTEXT_LIMIT), aliases,
      host: {...snapshot.host, truncated, gap: !continuous, status: fresh ? snapshot.host.status : 'unavailable', ...(staleSince ? {staleSince} : {})},
      sessions: sessions.map(session => ({...session, status: fresh ? session.status : 'stale'}))});
    this.previous.set(host, {epoch: snapshot.epoch, sequence: snapshot.sequence, fresh, expired, seenAt, staleSince});
    this.version++;
  }
  missing(host, now = Date.now()) {
    const last = this.hosts.get(host), prior = this.previous.get(host);
    if (!last) return;
    const expired = !(now - prior?.seenAt <= HOST_AGE);
    if (prior?.fresh === false && prior.expired === expired) return;
    const staleSince = prior?.staleSince ?? (Number.isFinite(prior?.seenAt) ? new Date(prior.seenAt).toISOString() : null);
    this.hosts.set(host, {...last, host: {...last.host, status: 'unavailable', gap: true, ...(staleSince ? {staleSince} : {})},
      sessions: last.sessions.map(session => ({...session, status: 'stale'}))});
    if (prior) Object.assign(prior, {fresh: false, expired, staleSince});
    this.version++;
  }
  value() {
    const values = [...this.hosts.values()], empty = emptyState(this.names, this.labels, this.viewer);
    // The image bytes never go into the state that every stream carries. The page asks for an image by its revision.
    return {sessions: values.flatMap(value => value.sessions).map(({icon, ...session}) => session), contexts: values.flatMap(value => value.contexts),
      events: [...this.events.values()].flatMap(events => [...events.values()]), sequence: this.sequence,
      aliases: Object.assign({}, ...values.map(value => value.aliases)),
      hosts: empty.hosts.map(host => ({...(this.hosts.get(host.id)?.host || host), label: host.label, role: host.role})),
      sampledAt: new Date().toISOString(), gap: values.length !== this.names.length || values.some(value => value.host.gap)};
  }
  // The icon of one bot session as bytes with its revision, or null.
  icon(id) {
    for (const value of this.hosts.values()) { const session = value.sessions.find(item => item.id === id);
      if (session?.icon) return {png: Buffer.from(session.icon, 'base64'), revision: session.iconRevision}; }
    return null;
  }
  async read(directory) {
    for (const host of this.names) {
      const path = join(directory, host + '.json');
      try {
        const info = await lstat(path), cached = this.files.get(host);
        if (info.isFile() && cached && cached.ino === info.ino && cached.mtimeMs === info.mtimeMs && cached.size === info.size) {
          this.apply(cached.snapshot);
        } else {
          const snapshot = await readSnapshot(path, host);
          if (info.isFile()) this.files.set(host, {ino: info.ino, mtimeMs: info.mtimeMs, size: info.size, snapshot});
          this.apply(snapshot);
        }
      } catch { this.files.delete(host); this.missing(host); }
    }
    this.prune();
    return this.value();
  }
}
