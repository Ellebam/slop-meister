// The text of a question as markup. An agent writes it, and it may hold what the agent read elsewhere, so it is untrusted.
// Every character is escaped first, and only the tags written in this file are added afterwards. A link takes http and https addresses only.
export const esc = s => String(s).replace(/[&<>"']/g, c => `&#${c.charCodeAt(0)};`);

const URL_RE = 'https?:\\/\\/(?:(?!&#(?:34|39|60|62);)[^\\s\\u0000])+';
const anchor = (u, w = u) => `<a href="${u}" target="_blank" rel="noopener noreferrer">${w}</a>`;
// Strip trailing sentence punctuation, unbalanced closing delimiters, and (in Markdown) emphasis asterisks.
function trimUrl(raw, mdMarks) {
  let u = raw, tail = '';
  for (;;) {
    const last = u.at(-1);
    if (!last) return [u, tail];
    if (/[.,:!?]/.test(last) || (mdMarks && last === '*') || (last === ';' && !/&#\d+;$/.test(u))) { tail = last + tail; u = u.slice(0, -1); continue; }
    const open = {')': '(', ']': '[', '}': '{'}[last];
    if (open && u.split(last).length > u.split(open).length) { tail = last + tail; u = u.slice(0, -1); continue; }
    return [u, tail];
  }
}
const linkBare = (s, put, links, mdMarks = false) => s
  .replace(new RegExp(`&#60;(${URL_RE})&#62;`, 'g'), (_, u) => put(links ? anchor(u) : u))
  .replace(new RegExp(`(^|[\\s([{:=\u0000*]|&#(?:34|39|60);)(${URL_RE})`, 'g'), (all, p, raw) => {
    const [u, tail] = trimUrl(raw, mdMarks);
    return /^https?:\/\/[^\s/.]/.test(u) ? `${p}${put(links ? anchor(u) : u)}${tail}` : all;
  });

// A kept part can hold an earlier kept part, such as code inside the label of a link.
const restore = (s, kept) => s.replace(/\u0000(\d+)\u0000/g, (_, i) => restore(kept[i], kept));

// Plain text with only bare http(s) URLs linked, for structured fields that must not parse Markdown emphasis or code.
export function linkify(s) { const kept = [], put = h => `\u0000${kept.push(h) - 1}\u0000`;
  return restore(linkBare(esc(String(s).replace(/\u0000/g, '')), put, true), kept); }

// Code ends at the next run of as many backticks, so it can hold a shorter or longer run. A run without an end stays text. Groups: the run, the code.
const CODE = '(`+)(?:([^\\n]*?[^`\\n])\\1(?!`)', CODES = new RegExp(CODE + ')?', 'g');

// The marks inside one line: code first, so its content takes no other mark, then links, bold and italic. Set `links` false inside a button, because HTML forbids links inside buttons.
export function inline(s, links = true) { const kept = [], put = h => `\u0000${kept.push(h) - 1}\u0000`;
  const withLinks = linkBare(
    esc(String(s).replace(/\u0000/g, ''))
      .replace(CODES, (all, _, c) => c ? put(`<code>${c.replace(/\//g, '/<wbr>')}</code>`) : all)
      .replace(/\[([^\]\n]+)\]\((https?:\/\/(?:(?!&#(?:34|39|60|62);)[^\s)\u0000])+)\)/g, (_, w, u) => put(links ? anchor(u, w) : w)),
    put, links, true);
  return restore(withLinks
    .replace(/\*\*([^*\n]+)\*\*/g, '<b>$1</b>').replace(/(^|[\s(])\*([^*\s][^*\n]*)\*(?=[\s).,;:!?]|$)/gm, '$1<i>$2</i>'), kept); }

// `rows` has the header row first.
export const table = rows => `<div class="tw"><table><tr>${rows[0].map(h => `<th>${inline(h)}</th>`).join('')}</tr>${rows.slice(1).map(r => `<tr>${r.map(c => `<td>${inline(c)}</td>`).join('')}</tr>`).join('')}</table></div>`;

// Text that goes somewhere else, such as a comment to post: as it will look there, or with `raw` its exact characters. One press on Source changes between the two.
export const quote = (text, raw) => `<div class="qd"><button type="button" class="pill" data-raw aria-pressed="${raw}">Source</button><blockquote class="${raw ? 'raw' : 'md'}">${raw ? esc(text).replace(/\r/g, '&#13;') : md(text, false, true)}</blockquote></div>`;

// The parts of a consent question. Agents often write them in one run, and each starts its own section here. A label inside code or a link is part of it.
const NAME = '(What happens|Action|Command|Target|Loss|Risk|Why|(?:Exact text|Text)(?: to \\w+)?)', LABEL = `(?:\\*\\*${NAME}(?::\\*\\*|\\*\\*:)|${NAME}:)(?=\\s|$)`;
const PARTS = new RegExp(`${CODE}(?:\\s+${LABEL})?)?|\\[[^\\]\\n]+\\]\\(https?://[^\\s)]+\\)(?:\\s+${LABEL})?|(?:^|\\n|[.!?)]\\s+)${LABEL}`, 'g');
const sections = p => p.replace(PARTS, (all, _run, _code, ...names) => { const name = names.slice(0, 6).find(Boolean); return name ? `${all.slice(0, all.lastIndexOf(name)).replace(/\*\*$/, '')}\u0000${name}\u0000` : all; }).split('\u0000');
// The line above a code block can say that the block is text for people, and not a command.
const SAYS_TEXT = /(?:^|[.!?]\s)\W*(?:(?:the|exact|full|new)\s+)*(?:text|comment|message|body|reply)\b[^.:]{0,40}:?\W*$/i;

// Markdown as agents write it: paragraphs with their line breaks, headings, lists, quotes, tables and fenced code. `quoted` is Markdown inside a quoted text, which gets no sections and no second switch.
export function md(src, raw = false, quoted = false) { const L = String(src).replace(/\u0000/g, '').replace(/\r\n?/g, '\n').split('\n'), out = [], lines = h => h.replace(/\n/g, '<br>'); let i = 0, m, above = '';
  const para = p => { if (p.trim()) out.push(`<p>${lines(inline(p.trim()))}</p>`); };
  const FENCE = /^\s*(`{3,})\s*([\w+-]*)\s*$/, HEAD = /^#{1,6}\s+(.*)$/, ITEM = /^\s*(?:[-*]|\d+[.)])\s+(.*)$/, QUOTE = /^\s*>\s?/, ROW = /^\s*\|.*\|\s*$/, RULE = /^\s*\|?\s*:?-{3,}:?\s*(\|\s*:?-{3,}:?\s*)*\|?\s*$/;
  const cells = l => l.trim().replace(/\\\|/g, '\u0000').replace(/^\||\|$/g, '').split('|').map(c => c.trim().replace(/\u0000/g, '|')), tableAt = k => ROW.test(L[k]) && k + 1 < L.length && RULE.test(L[k + 1]);
  const block = k => !L[k].trim() || FENCE.test(L[k]) || HEAD.test(L[k]) || ITEM.test(L[k]) || QUOTE.test(L[k]) || tableAt(k);
  while (i < L.length) { const l = L[i], said = above;
    if (!l.trim()) { i++; continue; }
    above = l;
    if ((m = FENCE.exec(l))) { const b = [], end = k => { const e = FENCE.exec(L[k]); return e && !e[2] && e[1].length >= m[1].length; }; i++; while (i < L.length && !end(i)) b.push(L[i++]); i++;
      out.push(!quoted && (/^(?:md|markdown)$/i.test(m[2]) || (!m[2] && SAYS_TEXT.test(said))) ? quote(b.join('\n'), raw) : `<pre><code>${esc(b.join('\n'))}</code></pre>`); continue; }
    if ((m = HEAD.exec(l))) { out.push(`<h4>${inline(m[1])}</h4>`); i++; continue; }
    if (tableAt(i)) { const rows = [cells(l)]; i += 2; while (i < L.length && ROW.test(L[i])) rows.push(cells(L[i++])); out.push(table(rows)); continue; }
    if (ITEM.test(l)) { const ord = /^\s*\d/.test(l), it = []; while (i < L.length && (m = ITEM.exec(L[i])) && /^\s*\d/.test(L[i]) === ord) { it.push(m[1]); i++; while (i < L.length && /^\s{2,}\S/.test(L[i]) && !ITEM.test(L[i])) it[it.length - 1] += '\n' + L[i++].trim(); }
      out.push(`<${ord ? `ol start="${/\d+/.exec(l)}"` : 'ul'}>${it.map(x => `<li>${lines(inline(x))}</li>`).join('')}</${ord ? 'ol' : 'ul'}>`); continue; }
    if (QUOTE.test(l)) { const b = []; while (i < L.length && QUOTE.test(L[i])) b.push(L[i++].replace(QUOTE, '')); out.push(quoted ? `<blockquote>${lines(inline(b.join('\n')))}</blockquote>` : quote(b.join('\n'), raw)); continue; }
    const p = [L[i++]]; while (i < L.length && !block(i)) p.push(L[i++]);
    above = p.at(-1); const [lead, ...rest] = quoted ? [p.join('\n')] : sections(p.join('\n')); para(lead);
    for (let k = 0; k < rest.length; k += 2) { out.push(`<h4>${esc(rest[k])}</h4>`); para(rest[k + 1]); } }
  return out.join(''); }
