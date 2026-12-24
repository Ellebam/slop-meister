#!/usr/bin/env node
// Do the names and explanation lines of the skills lead a model to the right one?
// Every round is one paid answer: node fixtures/skills/pick.mjs [--names] [--rounds <n>] <model>...
import { spawn } from 'node:child_process';
import { mkdtempSync, readFileSync, readdirSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

const root = join(import.meta.dirname, '../..');
const requests = JSON.parse(readFileSync(join(import.meta.dirname, 'requests.json')));
// The others only mention a word of a skill in an ordinary sentence.
const real = requests.filter((row) => row.skill).length;
const dir = join(root, 'assets/skills');
const skills = readdirSync(dir).map((name) => {
  const text = readFileSync(join(dir, name, 'SKILL.md'), 'utf8');
  return [name, text.match(/^description: *"?(.*?)"?$/m)[1]];
});

const args = process.argv.slice(2);
const names = args.includes('--names');
const at = args.indexOf('--rounds');
const rounds = at < 0 ? 1 : Number(args[at + 1]);
const models = args.filter((v, i) => !v.startsWith('--') && (at < 0 || i !== at + 1));
if (!models.length || !Number.isInteger(rounds) || rounds < 1)
  throw new Error('usage: pick.mjs [--names] [--rounds <n>] <model>...');

// The same round has the same order for every model.
const mixed = (list, seed) => {
  const out = [...list];
  for (let i = out.length - 1; i > 0; i--) {
    seed = (seed * 1103515245 + 12345) % 2147483648;
    const j = seed % (i + 1);
    [out[i], out[j]] = [out[j], out[i]];
  }
  return out;
};

const ask = (model, prompt) =>
  new Promise((done) => {
    const cwd = mkdtempSync(join(tmpdir(), 'pick-'));
    const [tool, ...flags] = model.startsWith('claude')
      ? ['claude', '-p', '--model', model, '--tools', '', '--setting-sources', '']
          .concat(['--no-session-persistence', '--strict-mcp-config'])
          .concat(['--system-prompt', 'You choose skills. Answer with JSON only.'])
      : ['codex', 'exec', '--model', model, '--sandbox', 'read-only']
          .concat(['--ephemeral', '--skip-git-repo-check', '-']);
    const child = spawn(tool, flags, { cwd, timeout: 280_000 });
    let out = '';
    let error = '';
    child.stdout.on('data', (data) => (out += data));
    child.stderr.on('data', (data) => (error += data));
    child.on('error', (e) => (error += e.message));
    child.on('close', () => {
      rmSync(cwd, { recursive: true });
      done([out, error]);
    });
    child.stdin.end(prompt);
  });

const round = async (model, n) => {
  const order = mixed(requests, 7 * n + 3);
  const prompt = `You are a coding agent. These skills are installed:
${mixed(skills, n + 1)
  .map(([name, line]) => `- ${name}${names ? '' : `: ${line}`}`)
  .join('\n')}

For each request name the ONE skill you would open first. Use only names from the list, or "none" if you cannot tell. Answer only with a JSON object, request number to skill name.

${order.map((row, i) => `${i + 1}. ${row.request}`).join('\n')}`;
  const [out, error] = await ask(model, prompt);
  let answer;
  try {
    answer = JSON.parse(out.match(/\{[^{}]*\}/)[0]);
  } catch {
    return `${model} round ${n + 1}: no answer. ${(error || out).slice(-300)}`;
  }
  const missed = [];
  const started = [];
  for (const [i, { skill, never, request }] of order.entries()) {
    const chosen = answer[i + 1];
    if (skill && chosen !== skill) missed.push(`  ${skill}, not ${chosen}: ${request}`);
    if (never && chosen === never) started.push(`  ${never} started: ${request}`);
  }
  if (missed.length > 1 || started.length) process.exitCode = 1;
  const right = `${real - missed.length} of ${real} right`;
  const quiet = `${started.length} of ${requests.length - real} ordinary sentences started a skill`;
  return [`${model} round ${n + 1}: ${right}, ${quiet}`, ...missed, ...started].join('\n');
};

const jobs = models.flatMap((model) => Array.from({ length: rounds }, (_, n) => [model, n]));
const rows = await Promise.all(jobs.map(([model, n]) => round(model, n)));
if (rows.some((row) => row.includes('no answer'))) process.exitCode = 1;
console.log(rows.join('\n'));
