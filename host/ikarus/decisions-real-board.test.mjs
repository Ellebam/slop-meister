// The stand-in board of the other Decisions tests can drift from the real one. These tests exercise Slopmeister's board backend end to end,
// imported as its own package like the decision_board role installs it. IKARUS_BOARD_SOURCE names the Slopmeister checkout.
import test from 'node:test';
import assert from 'node:assert/strict';
import {spawn, execFile} from 'node:child_process';
import {promisify} from 'node:util';
import {mkdtemp, rm, realpath, writeFile} from 'node:fs/promises';
import {existsSync} from 'node:fs';
import {createInterface} from 'node:readline';
import {dirname, join} from 'node:path';
import {tmpdir} from 'node:os';
import {fileURLToPath} from 'node:url';
import {startIkarus} from './decisions-board.fixture.mjs';

const source = dirname(fileURLToPath(import.meta.url)), RUN = 'run_0000000000f1';
const checkout = process.env.IKARUS_BOARD_SOURCE || fileURLToPath(new URL('../..', import.meta.url)), packages = join(checkout, 'slopmeister/session');
// Without a Slopmeister checkout there is no board to test against, so say so instead of failing.
// CI always provides one, so there a missing checkout fails and a broken route cannot pass as a skip.
const skip = existsSync(join(packages, 'decision_board/__init__.py')) ? false : `no Slopmeister checkout at ${checkout}, set IKARUS_BOARD_SOURCE`;
if (skip && process.env.CI === 'true') throw new Error(skip);
// The board's own page class on a loopback port. Tailscale Serve adds the login and the peer on the receiving side, so this launcher does that too.
// Modes: mac (X-Forwarded-For -> mac-device, no login), phone (operator login + phone-device), other-login, funnel, unknown-peer. All data is invented.
const LAUNCHER = `
import json, sys
from http.server import ThreadingHTTPServer
from pathlib import Path
from decision_board import service as board_service, store as board_store, validation

mode_file = Path(sys.argv[3])

class Front(board_service.Page):
    def parse_request(self):
        parsed = super().parse_request()
        if parsed:
            print(json.dumps(["request", self.command, self.path, self.headers.get("Content-Type", "")]), flush=True)
            mode = mode_file.read_text().strip()
            for h in ("Tailscale-User-Login", "X-Forwarded-For", "Tailscale-Funnel-Request"):
                del self.headers[h]
            self.headers["X-Forwarded-For"] = "100.64.0.1" if mode == "mac" else "100.64.0.2"
            if mode == "phone":
                self.headers["Tailscale-User-Login"] = "operator@example.test"
            elif mode == "other-login":
                self.headers["Tailscale-User-Login"] = "other@example.test"
            elif mode == "funnel":
                self.headers["Tailscale-User-Login"] = "operator@example.test"
                self.headers["Tailscale-Funnel-Request"] = "?1"
        return parsed

    def _device_id(self):
        mode = mode_file.read_text().strip()
        return "mac-device" if mode == "mac" else "phone-device" if mode == "phone" else "other-device"

server = ThreadingHTTPServer(("127.0.0.1", 0), Front)
origin = f"http://127.0.0.1:{server.server_port}"
server.settings = {"store": sys.argv[1], "origin": origin, "ikarus_origins": sys.argv[2], "operator": "operator@example.test",
                   "operator_device_id": "mac-device", "operator_phone_device_id": "phone-device"}
questions = [
    {"title": "Which day for the release?", "options": ["Tuesday", "Thursday"]},
    {"title": "Which hosts?", "options": ["north", "south", "west"], "input": {"type": "multiple"}},
    {"title": "Which order?", "options": ["docs", "tests", "code"], "input": {"type": "rank"}},
    {"title": "What is the name?"},
    {"title": "Selected number?", "input": {"type": "number", "min": 1, "max": 9}},
    {"title": "Note-only number?", "input": {"type": "number", "min": 1, "max": 9}},
    {"title": "Selected range?", "input": {"type": "range", "min": 10, "max": 20}},
    {"title": "Note-only range?", "input": {"type": "range", "min": 10, "max": 20}},
    {"title": "Remove this question?", "options": ["Yes", "No"]},
    {"title": "Confirm from phone?", "options": ["Alpha", "Beta"]},
]
numbers = [board_store.post(Path(sys.argv[1]), validation.address("${RUN}", "mac"), (q, "hollow")) for q in questions]
tokens = {str(q["number"]): q["token"] for q in board_store.opened(Path(sys.argv[1]))}
print(json.dumps(["ready", origin, numbers, tokens]), flush=True)
server.serve_forever()
`;
const READ = `import json, sys
from pathlib import Path
from decision_board import store as board_store
try:
    print(json.dumps({"ok": True, "data": board_store.read(Path(sys.argv[1]), board_store.ReadRequest("${RUN}", int(sys.argv[2]), environment="mac"))}))
except board_store.Refused as error:
    print(json.dumps({"ok": False, "error": str(error)}))`;

test('answers, slider notes, Mac remove, phone source and non-operator refusals work against the real decision board', {timeout: 240000, skip}, async t => {
  const directory = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-real-board-'))), store = join(directory, 'board.sqlite'), modeFile = join(directory, 'mode.txt');
  await writeFile(modeFile, 'mac');
  const python = {cwd: directory, env: {...process.env, PYTHONPATH: packages}};
  const ikarus = await startIkarus(), board = spawn('python3', ['-c', LAUNCHER, store, ikarus.origin, modeFile], {...python, stdio: ['ignore', 'pipe', 'inherit']}), requests = [];
  const readBoard = async n => JSON.parse((await promisify(execFile)('python3', ['-c', READ, store, String(n)], python)).stdout);
  try {
    const [origin, numbers, tokens] = await new Promise((resolve, reject) => {
      board.once('exit', code => reject(new Error(`the board launcher stopped with ${code}`)));
      createInterface({input: board.stdout}).on('line', line => { const [kind, ...rest] = JSON.parse(line); if (kind === 'ready') resolve(rest); else requests.push(rest); });
    });
    ikarus.config.board = origin;
    const page = await ikarus.open();
    const open = async n => { const row = page.locator(`#dz-body .qrow[data-q="${n}"]`); if (!await row.isVisible()) await page.locator('#dz-queue').click(); await row.click(); await page.locator('#dq-title').click(); };
    const send = async (n, sel, waitText) => { await page.locator(`#dq-foot ${sel}:not([aria-disabled])`).click(); await page.locator('#dz-bar', {hasText: `No. ${n} ${waitText}`}).waitFor(); };
    await page.waitForFunction(() => document.querySelector('#g-dz b').textContent === '10');
    await page.locator('#g-dz').click();
    await open(numbers[0]); await page.locator('#dq-scroll .opt', {hasText: 'Thursday'}).click(); await send(numbers[0], '[data-send]', 'sent');
    await open(numbers[1]); await page.locator('#dq-scroll .opt').nth(0).click(); await page.locator('#dq-scroll .opt').nth(2).click(); await send(numbers[1], '[data-send]', 'sent');
    await open(numbers[2]); for (const at of [2, 0, 1]) await page.locator(`#dq-scroll [data-rank="${at}"]`).click(); await send(numbers[2], '[data-send]', 'sent');
    await open(numbers[3]); await page.locator('#dq-scroll [data-text]').fill('gale'); await send(numbers[3], '[data-send]', 'sent');
    await open(numbers[4]); for (let i = 0; i < 3; i++) await page.locator('#dq-scroll [data-step="1"]').click(); await send(numbers[4], '[data-send]', 'sent');
    await open(numbers[5]); await page.locator('#dq-scroll [data-note]').fill('slider note'); await send(numbers[5], '[data-only]', 'sent');
    await open(numbers[6]); await page.locator('#dq-scroll [data-rstep="lo,1"]').click(); await send(numbers[6], '[data-send]', 'sent');
    await open(numbers[7]); await page.locator('#dq-scroll [data-note]').fill('range note'); await send(numbers[7], '[data-only]', 'sent');
    await open(numbers[8]); await page.locator('#dq-scroll [data-remove="1"]').click(); await send(numbers[8], '[data-remove="2"]', 'removed');
    // Non-operator callers at the allowed Ikarus origin get 403 without ACAO and change nothing.
    const token = tokens[String(numbers[9])];
    assert.ok(token);
    for (const badMode of ['other-login', 'funnel', 'unknown-peer']) {
      await writeFile(modeFile, badMode);
      const getR = await fetch(`${origin}/api/questions`, {headers: {Origin: ikarus.origin}});
      assert.equal(getR.status, 403); assert.equal(getR.headers.get('access-control-allow-origin'), null);
      for (const route of ['answer', 'remove']) {
        const postR = await fetch(`${origin}/api/${route}/${numbers[9]}`, {method: 'POST', headers: {Origin: ikarus.origin, 'Content-Type': 'application/x-www-form-urlencoded'}, body: new URLSearchParams({token, choice: '1'}).toString()});
        assert.equal(postR.status, 403); assert.equal(postR.headers.get('access-control-allow-origin'), null);
      }
    }
    const qPhoneAfter = (await readBoard(numbers[9])).data;
    assert.deepEqual([qPhoneAfter.state, qPhoneAfter.answer], ['open', null]);
    await writeFile(modeFile, 'other-login');
    await page.evaluate(() => document.dispatchEvent(new Event('visibilitychange')));
    await page.locator('#dz-bar', {hasText: 'Decisions cannot reach the board'}).waitFor();
    assert.equal(await page.locator('#g-dz b').innerText(), '–');
    await writeFile(modeFile, 'phone');
    await page.evaluate(() => document.dispatchEvent(new Event('visibilitychange')));
    await page.waitForFunction(() => document.querySelector('#g-dz b').textContent === '1');
    await open(numbers[9]); await page.locator('#dq-scroll .opt', {hasText: 'Beta'}).click(); await send(numbers[9], '[data-send]', 'sent');
    assert.equal(await page.locator('#g-dz b').innerText(), '0');
    const ans = await Promise.all(numbers.map(n => readBoard(n)));
    assert.deepEqual([ans[0].data.answer.choice, ans[0].data.answer.option, ans[0].data.answer.source], [2, 'Thursday', 'mac']);
    assert.deepEqual([ans[1].data.answer.value, ans[1].data.answer.source], [[1, 3], 'mac']);
    assert.deepEqual([ans[2].data.answer.value, ans[2].data.answer.source], [[3, 1, 2], 'mac']);
    assert.deepEqual([ans[3].data.answer.note, ans[3].data.answer.source], ['gale', 'mac']);
    assert.deepEqual([ans[4].data.answer.value, ans[4].data.answer.source], [3, 'mac']);
    assert.deepEqual([ans[5].data.answer.type, ans[5].data.answer.value, ans[5].data.answer.note, ans[5].data.answer.source], ['number', null, 'slider note', 'mac']);
    assert.deepEqual([ans[6].data.answer.value, ans[6].data.answer.source], [[11, 20], 'mac']);
    assert.deepEqual([ans[7].data.answer.type, ans[7].data.answer.value, ans[7].data.answer.note, ans[7].data.answer.source], ['range', null, 'range note', 'mac']);
    assert.equal(ans[8].ok, false); assert.match(ans[8].error, /removed from the board by the operator/);
    assert.deepEqual([ans[9].data.answer.choice, ans[9].data.answer.option, ans[9].data.answer.source], [2, 'Beta', 'phone']);
    assert.deepEqual([...new Set(requests.map(([method]) => method))].sort(), ['GET', 'POST']);
    assert.deepEqual(ikarus.errors.filter(e => !/Access-Control-Allow-Origin|Failed to load resource/.test(e)), []);
    t.diagnostic(`the board stored all types (${ans[0].data.answer.source} and ${ans[9].data.answer.source}), removed Q${numbers[8]}, and refused non-operators`);
  } finally { board.removeAllListeners('exit'); board.kill(); await ikarus.stop(); await rm(directory, {recursive: true}); }
});
// A local board needs no Tailscale. It admits this machine's exact Host and the listed Ikarus origin, and records the source local.
// The question carries two real PNG screenshots, so the image route and its cleanup run end to end.
const LOCAL = `
import base64, json, struct, sys, zlib
from http.server import ThreadingHTTPServer
from pathlib import Path
from decision_board import service as board_service, store as board_store, validation

server = ThreadingHTTPServer(("127.0.0.1", 0), board_service.Page)
origin = f"http://127.0.0.1:{server.server_port}"
server.settings = {"mode": "local", "store": sys.argv[1], "origin": origin, "ikarus_origins": sys.argv[2]}
def png(rgb):
    chunk = lambda kind, data: struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
    rows = b"".join(b"\\0" + bytes(rgb) * 64 for _ in range(48))
    head = struct.pack(">IIBBBBB", 64, 48, 8, 2, 0, 0, 0)
    return base64.b64encode(b"\\x89PNG\\r\\n\\x1a\\n" + chunk(b"IHDR", head) + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b"")).decode()
question = {"title": "Which day for the release?", "options": ["Tuesday", "Thursday"], "images": [png((40, 120, 200)), png((200, 80, 40))]}
number = board_store.post(Path(sys.argv[1]), validation.address("${RUN}", ""), (question, "hollow"))
print(json.dumps([origin, number]), flush=True)
server.serve_forever()
`;

test('Decisions answers a local board without Tailscale and the answer records the source local', {timeout: 120000, skip}, async () => {
  const directory = await realpath(await mkdtemp(join(tmpdir(), '.ikarus-local-board-'))), store = join(directory, 'board.sqlite');
  // An empty PATH keeps every tailscale command out of the board's reach.
  const executable = (await promisify(execFile)('python3', ['-c', 'import sys; print(sys.executable)'])).stdout.trim();
  const python = {cwd: directory, env: {...process.env, PYTHONPATH: packages, PATH: directory}};
  const ikarus = await startIkarus(), board = spawn(executable, ['-c', LOCAL, store, ikarus.origin], {...python, stdio: ['ignore', 'pipe', 'inherit']});
  try {
    const [origin, number] = await new Promise((resolve, reject) => {
      board.once('exit', code => reject(new Error(`the local board stopped with ${code}`)));
      createInterface({input: board.stdout}).once('line', line => resolve(JSON.parse(line)));
    });
    const refused = await fetch(`${origin}/api/questions`, {headers: {Origin: 'http://127.0.0.1:1'}});
    assert.equal(refused.status, 403); assert.equal(refused.headers.get('access-control-allow-origin'), null);
    ikarus.config.board = origin;
    const page = await ikarus.open();
    await page.waitForFunction(() => document.querySelector('#g-dz b').textContent === '1');
    await page.locator('#g-dz').click();
    const row = page.locator(`#dz-body .qrow[data-q="${number}"]`);
    if (!await row.isVisible()) await page.locator('#dz-queue').click();
    await row.click(); await page.locator('#dq-title').click();
    // both screenshots come from the real image route, and another origin may not read one
    await page.waitForFunction(() => { const l = [...document.querySelectorAll('#dq-scroll .b-img img')]; return l.length === 2 && l.every(i => i.complete && i.naturalWidth === 64); });
    const foreign = await fetch(`${origin}/api/image/${number}/1`, {headers: {Origin: 'http://127.0.0.1:1'}});
    assert.equal(foreign.status, 403); assert.equal(foreign.headers.get('access-control-allow-origin'), null);
    await page.locator('#dq-scroll .opt', {hasText: 'Thursday'}).click();
    await page.locator('#dq-foot [data-send]:not([aria-disabled])').click();
    await page.locator('#dz-bar', {hasText: `No. ${number} sent`}).waitFor();
    const read = `import json, sys\nfrom pathlib import Path\nfrom decision_board import store\nprint(json.dumps(store.read(Path(sys.argv[1]), store.ReadRequest("${RUN}", ${number}))["answer"]))`;
    const answer = JSON.parse((await promisify(execFile)(executable, ['-c', read, store], python)).stdout);
    assert.deepEqual([answer.choice, answer.option, answer.source], [2, 'Thursday', 'local']);
    // the answer took the screenshots off the board
    const left = `import sqlite3, sys\nprint(sqlite3.connect(sys.argv[1]).execute("SELECT count(*) FROM image").fetchone()[0])`;
    assert.equal((await promisify(execFile)(executable, ['-c', left, store], python)).stdout.trim(), '0');
    assert.deepEqual(ikarus.errors.filter(e => !/Access-Control-Allow-Origin|Failed to load resource/.test(e)), []);
  } finally { board.removeAllListeners('exit'); board.kill(); await ikarus.stop(); await rm(directory, {recursive: true}); }
});
